//! Instance discovery (`WellKnownFluxerResponse` in
//! `fork:packages/schema/src/domains/instance/InstanceSchemas.ts`), served at
//! `GET {instance}/api/.well-known/fluxer`.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::{GifConfig, StatusPage};
use crate::lenient::lenient_option;
use crate::limits::LimitConfig;

/// The discovery document. Only the parts the client uses are modelled; captcha and branding
/// come with the sub-projects that use them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WellKnown {
    /// Version of the API server code. The server sends a JSON integer; it is held as its
    /// decimal text and written back as an integer. A string is accepted too.
    #[serde(with = "code_version")]
    pub api_code_version: String,
    pub endpoints: Endpoints,
    /// The instance's limits (screen-share quality entitlement and bitrate ceiling, ...).
    /// `None` when the instance sends none, or limits this client cannot read: those cost
    /// only the limits, never the discovery document. Resolve with [`crate::limits::resolve`].
    /// Boxed: the document travels inside `CoreEvent`, whose size this would otherwise grow.
    #[serde(
        default,
        deserialize_with = "lenient_limits",
        skip_serializing_if = "Option::is_none"
    )]
    pub limits: Option<Box<LimitConfig>>,
    /// `features` (`InstanceFeaturesSchema`), raw: only the account identity settings are
    /// read so far ([`WellKnown::uses_unique_usernames`]).
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub features: serde_json::Value,
    /// The GIF provider (`gif`). `None` when the instance sends none or something unreadable.
    /// Boxed: the document travels inside `CoreEvent`.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub gif: Option<Box<GifConfig>>,
    /// `community` (`InstanceCommunitySchema`), raw, read through
    /// [`WellKnown::stock_community`] and [`WellKnown::personal_notes_enabled`]. Boxed: the
    /// document travels inside `CoreEvent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub community: Option<Box<Value>>,
    /// `registration` and `app_public`, raw, read through [`WellKnown::registration`].
    /// Boxed (one pointer for both): the document travels inside `CoreEvent`.
    #[serde(flatten)]
    pub sign_up: Box<SignUpParts>,
}

/// The parts of the discovery document the registration form reads, raw.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SignUpParts {
    /// `registration` (`InstanceRegistrationSchema`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration: Option<Value>,
    /// `app_public` (`AppPublicConfigSchema`); only `registration.collect_date_of_birth`,
    /// `legal`, and the product name and status page of `branding` are read so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_public: Option<Value>,
}

/// An instance's public registration mode (`InstanceRegistrationModeSchema`,
/// `fork:packages/constants/src/AccountConfigConstants.ts` `RegistrationModes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RegistrationMode {
    /// Anyone can register. Also what an unknown or missing mode reads as: the original only
    /// tests for `closed` (`AuthRegisterFormCore.tsx` `isPublicRegistrationClosed`).
    #[default]
    Open,
    /// Anyone can register; an admin approves each new account before it can sign in.
    Approval,
    /// Public registration is closed; only an admin's registration link creates accounts.
    Closed,
}

/// What the registration form needs to know about the instance, from the discovery document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegistrationPolicy {
    /// `registration.mode`.
    pub mode: RegistrationMode,
    /// `registration.admin_registration_urls_enabled`: admins can hand out registration
    /// links, which the closed notice mentions.
    pub admin_registration_urls_enabled: bool,
    /// The form asks for the date of birth: `app_public.registration.collect_date_of_birth`,
    /// unless `features.date_of_birth_step` moves the question after sign-up (the
    /// original's `asksDateOfBirthAtSignUp`, `DateOfBirthRules.ts`).
    pub collect_date_of_birth: bool,
    /// `app_public.legal.terms_url`: the form says creating the account accepts these terms
    /// (`RegistrationLegalNotice.tsx`). Only an http(s) URL is kept. Without one, an
    /// instance that is not self-hosted (`features.self_hosted`) has its marketing site's
    /// `{endpoints.marketing}/terms` (`getRegistrationLegalConsentConfig`, #1352).
    pub terms_url: Option<String>,
    /// `app_public.legal.privacy_url`: the form links the privacy policy. Only an http(s)
    /// URL is kept; the fallback is `{endpoints.marketing}/privacy`, as for the terms.
    pub privacy_url: Option<String>,
}

/// The instance's community guidelines, which "Create a community" asks the user to follow
/// (`GuildCreateShared.tsx`: `Routes.guidelines()`, `RuntimeConfig.guidelinesUrl`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommunityGuidelines {
    /// `app_public.branding.product_name` ("Fluxer" when the document has none).
    pub product_name: String,
    /// `app_public.legal.guidelines_url`; only an http(s) URL is kept.
    pub url: String,
}

/// Reads `limits`, giving `None` when it is `null` or unreadable.
fn lenient_limits<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Box<LimitConfig>>, D::Error> {
    Ok(match Value::deserialize(deserializer)? {
        Value::Null => None,
        value => serde_json::from_value(value).ok().map(Box::new),
    })
}

impl WellKnown {
    /// `usesUniqueUsernames` (`fork:fluxer_app/src/features/app/utils/AccountIdentityFeatures.ts`):
    /// an instance where people sign in with a username has no tags, otherwise `tag_style`
    /// decides, `random` (tags shown) when it is missing.
    #[must_use]
    pub fn uses_unique_usernames(&self) -> bool {
        let identity = self
            .features
            .get("account_identity")
            .and_then(|v| v.as_str());
        if identity == Some("username") {
            return true;
        }
        self.features.get("tag_style").and_then(|v| v.as_str()) == Some("none")
    }

    /// `features.presence_activities`: the server accepts and publishes `activities` in
    /// presence (`InstanceSchemas.ts:219` of the server branch; "missing means false").
    /// Absent, `false` or not a boolean: not supported. READY confirms or overrides it
    /// ([`ReadyPayload::presence_activities`](crate::gateway::ReadyPayload::presence_activities)).
    #[must_use]
    pub fn presence_activities(&self) -> bool {
        self.features
            .get("presence_activities")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.member_cosmetics`: the server has member cosmetics (banners behind member-list
    /// rows and name fonts; the fork's `feature/member-cosmetics`). Absent, `false` or not a
    /// boolean: not supported, and the client sends no cosmetics request at all (there is no
    /// probe). READY replaces it
    /// ([`ReadyPayload::member_cosmetics`](crate::gateway::ReadyPayload::member_cosmetics)).
    #[must_use]
    pub fn member_cosmetics(&self) -> bool {
        self.features
            .get("member_cosmetics")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.game_icons`: the server attaches stored game icons to activities and answers
    /// `POST /game-icons/steam/lookup` (game icons spec §5.3, §6.7). Absent, `false` or not a
    /// boolean: not supported, and the client sends no `steam_app_id`, makes no game icon
    /// request and draws no icon (there is no probe). READY replaces it
    /// ([`ReadyPayload::game_icons`](crate::gateway::ReadyPayload::game_icons)).
    #[must_use]
    pub fn game_icons(&self) -> bool {
        self.features
            .get("game_icons")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.personal_nameplates`: the server has personal name banners (users upload a
    /// banner of their own; personal name banners spec §5.7). Absent, `false` or not a
    /// boolean: not supported. It is only reported: the client sends a personal request or
    /// field only after a live READY listed the feature
    /// ([`ReadyPayload::personal_nameplates`](crate::gateway::ReadyPayload::personal_nameplates)),
    /// never on this flag alone.
    #[must_use]
    pub fn personal_nameplates(&self) -> bool {
        self.features
            .get("personal_nameplates")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.flag_banners`: the server has flag banners (members wear a country's flag,
    /// drawn by the client; #1528). Absent, `false` or not a boolean: not supported. Only
    /// reported, as [`personal_nameplates`](Self::personal_nameplates): the client shows flag
    /// UI and sends a `flag` only after a live READY listed `flag_banners`.
    #[must_use]
    pub fn flag_banners(&self) -> bool {
        self.features
            .get("flag_banners")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.guild_tags`: the server has community tags (#1530). Only reported, as
    /// [`flag_banners`](Self::flag_banners): the client shows tag UI and sends tag requests
    /// only after a live READY listed `guild_tags`.
    #[must_use]
    pub fn guild_tags(&self) -> bool {
        self.features
            .get("guild_tags")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.nameplate_switches_external`: a community may set `nameplate_flags` bits 1 and 4
    /// (#1541). Only reported, as [`guild_tags`](Self::guild_tags): the client shows the two
    /// switches and sends their bits only after a live READY listed
    /// `nameplate_switches_external`.
    #[must_use]
    pub fn nameplate_switches(&self) -> bool {
        self.features
            .get("nameplate_switches_external")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.unread_counts`: the server counts unread messages (unread counts spec §5.1).
    /// Only reported, as [`guild_tags`](Self::guild_tags): the client draws counts and asks
    /// for them only after a live READY listed `unread_counts`.
    #[must_use]
    pub fn unread_counts(&self) -> bool {
        self.features
            .get("unread_counts")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.identifier_first`: signing in starts with `POST /auth/identify`, which says
    /// how the account signs in. Absent, `false` or not a boolean: not supported, and the
    /// client asks for the password as before (there is no probe).
    #[must_use]
    pub fn identifier_first(&self) -> bool {
        self.features
            .get("identifier_first")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// `features.email_codes`: the instance can send sign-in codes by email
    /// (`POST /auth/email-code/send`). Absent, `false` or not a boolean: it cannot.
    #[must_use]
    pub fn email_codes(&self) -> bool {
        self.features
            .get("email_codes")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// The instance's stock community (`GuildCommunityUtils.isStockCommunityGuild`): the
    /// community every user joins on a single-community instance, which nobody may delete.
    /// `None` unless `community.single_community` is `true` and
    /// `community.single_community_guild_id` is a snowflake.
    #[must_use]
    pub fn stock_community(&self) -> Option<crate::Snowflake> {
        let community = self.community.as_deref()?;
        if community.get("single_community").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        community
            .get("single_community_guild_id")
            .and_then(Value::as_str)
            .and_then(|id| id.parse::<u64>().ok())
            .map(crate::Snowflake)
    }

    /// `community.personal_notes_enabled`: every user has a Personal Notes channel. Absent or
    /// not a boolean: enabled, as the original reads it (`Channels.ts` `personalNotesEnabled`).
    #[must_use]
    pub fn personal_notes_enabled(&self) -> bool {
        self.community
            .as_deref()
            .and_then(|community| community.get("personal_notes_enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    /// `features.soundboard`: whether the instance has the soundboard (#1407). The soundboard
    /// is the fork server's feature; upstream servers have none of its routes. `None` when
    /// the key is absent or not a boolean: the document does not say, and the client asks
    /// `GET /soundboard-default-sounds` instead (`flaxative_core::Session::soundboard`).
    #[must_use]
    pub fn soundboard(&self) -> Option<bool> {
        self.features.get("soundboard").and_then(Value::as_bool)
    }

    /// The instance's community guidelines (`app_public.legal.guidelines_url`, with the
    /// product name of `app_public.branding`); `None` without an http(s) URL. The hosted
    /// marketing site's page the original falls back to is never this client's instance.
    #[must_use]
    pub fn community_guidelines(&self) -> Option<CommunityGuidelines> {
        let app_public = self.sign_up.app_public.as_ref()?;
        let url = app_public
            .get("legal")
            .and_then(|legal| legal.get("guidelines_url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|url| url.starts_with("https://") || url.starts_with("http://"))?;
        let product_name = app_public
            .get("branding")
            .and_then(|branding| branding.get("product_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Fluxer");
        Some(CommunityGuidelines {
            product_name: product_name.to_owned(),
            url: url.to_owned(),
        })
    }

    /// The instance's status page (`app_public.branding.status_page_url`, with
    /// `status_page_format` or the older `status_page_instatus`); `None` without an http(s)
    /// URL.
    #[must_use]
    pub fn status_page(&self) -> Option<StatusPage> {
        StatusPage::from_branding(self.sign_up.app_public.as_ref()?.get("branding")?)
    }

    /// The instance's registration settings. Every part is read on its own and a missing
    /// or malformed one takes its default (open, no registration links, no date of birth),
    /// so a document of an older or odd instance still opens the form.
    #[must_use]
    pub fn registration(&self) -> RegistrationPolicy {
        let registration = self.sign_up.registration.as_ref().unwrap_or(&Value::Null);
        let app_public = self.sign_up.app_public.as_ref().unwrap_or(&Value::Null);
        let mode = match registration.get("mode").and_then(Value::as_str) {
            Some("closed") => RegistrationMode::Closed,
            Some("approval") => RegistrationMode::Approval,
            _ => RegistrationMode::Open,
        };
        let admin_registration_urls_enabled = registration
            .get("admin_registration_urls_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let collects = app_public
            .get("registration")
            .and_then(|registration| registration.get("collect_date_of_birth"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let later_step = self
            .features
            .get("date_of_birth_step")
            .and_then(Value::as_bool)
            == Some(true);
        let web = |url: &str| url.starts_with("https://") || url.starts_with("http://");
        // `isSelfHosted ? null : `${marketingEndpoint}/<page>``: a hosted instance that names
        // no page links its marketing site's.
        let self_hosted = self.features.get("self_hosted").and_then(Value::as_bool) == Some(true);
        let marketing = self
            .endpoints
            .marketing
            .as_deref()
            .map(|url| url.trim().trim_end_matches('/'))
            .filter(|url| !self_hosted && web(url));
        // `legal.<name> ?? fallback`: a value that is there but no web address is dropped
        // without falling back.
        let legal = |name: &str, page: &str| match app_public
            .get("legal")
            .and_then(|legal| legal.get(name))
            .filter(|value| !value.is_null())
        {
            Some(value) => value
                .as_str()
                .map(str::trim)
                .filter(|url| web(url))
                .map(str::to_owned),
            None => marketing.map(|site| format!("{site}/{page}")),
        };
        RegistrationPolicy {
            mode,
            admin_registration_urls_enabled,
            collect_date_of_birth: collects && !later_step,
            terms_url: legal("terms_url", "terms"),
            privacy_url: legal("privacy_url", "privacy"),
        }
    }
}

/// Base URLs of the instance's services (`InstanceEndpointsSchema`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Endpoints {
    /// Authenticated API requests.
    pub api: String,
    pub api_client: String,
    pub api_public: String,
    /// WebSocket URL of the gateway.
    pub gateway: String,
    /// Media proxy.
    pub media: String,
    /// Static assets: avatars, icons, emojis.
    pub static_cdn: String,
    pub webapp: String,
    /// Proxied attachment uploads, when the instance has a relay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_relay: Option<String>,
    /// Base URL of invite links (`{invite}/{code}`; `InstanceSchemas.ts:170`). Required by
    /// the schema; `None` when an older instance leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite: Option<String>,
    /// The marketing website (`marketing`). Required by the schema; `None` when an older
    /// instance leaves it out. Links to it are trusted (`configuredTrustedDomainPatterns`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marketing: Option<String>,
    /// Base URL of gift links (`gift`). Required by the schema; `None` when an older
    /// instance leaves it out. Links to it are trusted (`configuredTrustedDomainPatterns`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gift: Option<String>,
}

mod code_version {
    use std::fmt;

    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};

    /// Writes canonical decimal text as a JSON integer, anything else as a string, so both
    /// wire forms round-trip.
    pub(super) fn serialize<S: Serializer>(value: &str, serializer: S) -> Result<S::Ok, S::Error> {
        match value.parse::<u64>() {
            Ok(number) if number.to_string() == value => serializer.serialize_u64(number),
            _ => serializer.serialize_str(value),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<String, D::Error> {
        struct VersionVisitor;

        impl Visitor<'_> for VersionVisitor {
            type Value = String;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an API code version as an integer or a string")
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<String, E> {
                Ok(v.to_string())
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<String, E> {
                Ok(v.to_string())
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<String, E> {
                Ok(v.to_owned())
            }
        }

        deserializer.deserialize_any(VersionVisitor)
    }
}
