//! The update manifest, channels and release versions (auto-update spec §3.2, §3.5, §4.3).
//!
//! One JSON document per release (`latest.json`), copied to the channel feeds
//! (`nightly.json`, `stable.json`). [`parse_manifest`] reads it and applies every rule of the
//! spec, so the rest of the client only ever sees a validated [`Manifest`]: a release version
//! that orders, asset URLs on the feed's own origin, a SHA-256 and a size that bound the
//! download, and a file name that is safe as a staging file name. Pure data, no I/O.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::{Host, Url};

/// The manifest schema this client reads. A higher one is [`ManifestError::UnsupportedSchema`].
pub const SCHEMA_VERSION: u32 = 1;

/// The largest asset the client accepts: 1 GiB.
pub const MAX_ASSET_SIZE: u64 = 1 << 30;

/// What an asset `name` must look like: `[A-Za-z0-9._+-]{1,128}`, no leading dot. The name
/// becomes the staging file name, so it never carries a path separator, a drive or `..`.
pub const ASSET_NAME_PATTERN: &str = "[A-Za-z0-9._+-]{1,128}, no leading dot";

/// A release version `YYYY.MMDD.N` (`2026.0105.412`): year, month-day as written by
/// `date +%m%d`, CI run number. Orders by year, then date, then run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ReleaseVersion {
    pub year: u16,
    pub mmdd: u16,
    pub n: u32,
}

/// A string that is not a release version (`YYYY.MMDD.N`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a release version (YYYY.MMDD.N)")]
pub struct ParseReleaseVersionError;

fn is_month_day(mmdd: u16) -> bool {
    (1..=12).contains(&(mmdd / 100)) && (1..=31).contains(&(mmdd % 100))
}

impl ReleaseVersion {
    /// Velopack's package version: SemVer 2 forbids leading zeros, so `mmdd` is written as a
    /// plain number (`2026.105.412`). Order-preserving (update §3.5).
    #[must_use]
    pub fn velopack_version(&self) -> String {
        format!("{}.{}.{}", self.year, self.mmdd, self.n)
    }

    /// The inverse of [`velopack_version`](Self::velopack_version): three plain numbers (no sign,
    /// no leading zero), `mmdd` a month-day. `None` for anything else.
    #[must_use]
    pub fn from_velopack_version(s: &str) -> Option<ReleaseVersion> {
        fn plain(part: &str) -> Option<u64> {
            let well_formed = !part.is_empty()
                && part.len() <= 10
                && part.bytes().all(|b| b.is_ascii_digit())
                && (part == "0" || !part.starts_with('0'));
            well_formed.then(|| part.parse().ok()).flatten()
        }
        let mut parts = s.split('.');
        let (year, mmdd, n) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        let year = u16::try_from(plain(year)?).ok().filter(|y| *y <= 9999)?;
        let mmdd = u16::try_from(plain(mmdd)?)
            .ok()
            .filter(|m| is_month_day(*m))?;
        let n = u32::try_from(plain(n)?).ok()?;
        Some(ReleaseVersion { year, mmdd, n })
    }
}

impl FromStr for ReleaseVersion {
    type Err = ParseReleaseVersionError;

    /// Strictly `^\d{4}\.\d{4}\.\d+$` (ASCII digits), `MMDD` a month-day. A development
    /// version (`0.0.0-dev+<sha>`) or a Velopack version (`2026.105.412`) is an error.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        fn digits(part: &str) -> Option<&str> {
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then_some(part)
        }
        let mut parts = s.split('.');
        let (Some(year), Some(mmdd), Some(n), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(ParseReleaseVersionError);
        };
        let year = digits(year).filter(|p| p.len() == 4);
        let mmdd = digits(mmdd).filter(|p| p.len() == 4);
        let (Some(year), Some(mmdd), Some(n)) = (year, mmdd, digits(n)) else {
            return Err(ParseReleaseVersionError);
        };
        let year: u16 = year.parse().map_err(|_| ParseReleaseVersionError)?;
        let mmdd: u16 = mmdd.parse().map_err(|_| ParseReleaseVersionError)?;
        let n: u32 = n.parse().map_err(|_| ParseReleaseVersionError)?;
        if !is_month_day(mmdd) {
            return Err(ParseReleaseVersionError);
        }
        Ok(ReleaseVersion { year, mmdd, n })
    }
}

impl fmt::Display for ReleaseVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}.{:04}.{}", self.year, self.mmdd, self.n)
    }
}

impl Serialize for ReleaseVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for ReleaseVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(D::Error::custom)
    }
}

/// An update channel. Serialised lowercase (`"nightly"`, `"stable"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Nightly,
    Stable,
}

impl Channel {
    pub const ALL: [Channel; 2] = [Channel::Nightly, Channel::Stable];

    /// The wire name, also the feed file's stem (`nightly.json`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Nightly => "nightly",
            Channel::Stable => "stable",
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A key of the manifest's `assets` map. Unknown keys are kept as `Other` (never an error).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlatformKey {
    LinuxX86_64,
    WindowsX86_64,
    Other(String),
}

impl PlatformKey {
    /// The key of the platform this binary was built for, from `cfg!` only; `None` on a
    /// platform no release is built for.
    #[must_use]
    pub fn current() -> Option<PlatformKey> {
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Some(PlatformKey::LinuxX86_64)
        } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            Some(PlatformKey::WindowsX86_64)
        } else {
            None
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            PlatformKey::LinuxX86_64 => "linux-x86_64",
            PlatformKey::WindowsX86_64 => "windows-x86_64",
            PlatformKey::Other(key) => key,
        }
    }

    fn from_wire(key: &str) -> PlatformKey {
        match key {
            "linux-x86_64" => PlatformKey::LinuxX86_64,
            "windows-x86_64" => PlatformKey::WindowsX86_64,
            other => PlatformKey::Other(other.to_owned()),
        }
    }
}

impl fmt::Display for PlatformKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for PlatformKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for PlatformKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(PlatformKey::from_wire(&String::deserialize(deserializer)?))
    }
}

/// What an asset is, which decides how it is installed. An unknown kind makes that one asset
/// unusable for an in-place update (manual download), never an error.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AssetKind {
    /// A Linux AppImage, swapped in place.
    AppImage,
    /// The lone portable Windows exe shipped before the Velopack installer.
    Exe,
    /// A zip archive (parseable, no longer produced).
    Zip,
    /// The Windows Velopack `Setup.exe` (Text chat 63). The asset's extra `velopack` object is
    /// trusted only for canonical Aurora installer receipts; historical metadata is ignored.
    Velopack,
    Unknown(String),
}

impl AssetKind {
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            AssetKind::AppImage => "appimage",
            AssetKind::Exe => "exe",
            AssetKind::Zip => "zip",
            AssetKind::Velopack => "velopack",
            AssetKind::Unknown(kind) => kind,
        }
    }

    fn from_wire(kind: &str) -> AssetKind {
        match kind {
            "appimage" => AssetKind::AppImage,
            "exe" => AssetKind::Exe,
            "zip" => AssetKind::Zip,
            "velopack" => AssetKind::Velopack,
            other => AssetKind::Unknown(other.to_owned()),
        }
    }
}

impl fmt::Display for AssetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for AssetKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for AssetKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(AssetKind::from_wire(&String::deserialize(deserializer)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuroraFeedVariant {
    Standard,
    Preview,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VelopackReceipt {
    pub package_id: String,
    pub version: String,
    pub feed: String,
    pub package: VelopackPackageReceipt,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VelopackPackageReceipt {
    pub name: String,
    pub sha256: [u8; 32],
    pub size: u64,
}

/// One downloadable file of a release, validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    /// A safe file name ([`ASSET_NAME_PATTERN`]); the only use is the staging file name.
    pub name: String,
    /// Absolute, on the feed's origin, `https` (or `http` on a loopback host).
    pub url: Url,
    pub sha256: [u8; 32],
    /// 1 ..= [`MAX_ASSET_SIZE`] bytes.
    pub size: u64,
    pub kind: AssetKind,
    /// Present only for valid metadata on a canonical Aurora Setup.exe asset.
    pub velopack: Option<VelopackReceipt>,
}

/// The most versions of a manifest's [`Manifest::changelog`] the client keeps.
pub const MAX_CHANGELOG_VERSIONS: usize = 60;
/// The most lines of one changelog version the client keeps.
pub const MAX_CHANGELOG_ENTRIES: usize = 40;
/// The most characters of one changelog line; a longer one is cut and ends with "…".
pub const MAX_CHANGELOG_TEXT: usize = 300;
/// The largest issue number a changelog line may carry.
pub const MAX_CHANGELOG_ISSUE: u32 = 9_999_999;

/// What kind of change a changelog line is (`CHANGELOG.md`'s subsections).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ChangeKind {
    /// `### Highlights`: the big changes, shown first.
    Highlight,
    /// `### Fixes`.
    Fix,
    /// `### Other`, and any kind this client does not know.
    Other,
}

/// One line of the changelog: plain text, an optional issue number (never a URL: the client
/// builds the link from the number).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangelogEntry {
    pub kind: ChangeKind,
    /// Without control characters or direction overrides, whitespace collapsed, at most
    /// [`MAX_CHANGELOG_TEXT`] characters; never empty.
    pub text: String,
    /// 1 ..= [`MAX_CHANGELOG_ISSUE`].
    pub issue: Option<u32>,
}

/// The lines one release version brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangelogVersion {
    pub version: ReleaseVersion,
    /// 1 ..= [`MAX_CHANGELOG_ENTRIES`] lines, in the release's order.
    pub entries: Vec<ChangelogEntry>,
}

/// A validated update manifest (`schema` 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub schema: u32,
    pub channel: Channel,
    pub version: ReleaseVersion,
    /// 7–40 hex digits, lowercased.
    pub commit: String,
    pub branch: Option<String>,
    /// RFC 3339, as written.
    pub published_at: String,
    /// The release page; on the feed's origin. A notes URL that breaks the URL rules is dropped
    /// (it is only a link), never an error.
    pub notes_url: Option<Url>,
    /// A client older than this does not auto-apply the release (manual path).
    pub minimum_version: Option<ReleaseVersion>,
    pub assets: BTreeMap<PlatformKey, Asset>,
    /// What changed, newest version first ([`parse_changelog`]); empty when the manifest has
    /// none or it is unreadable (never an error: it is only text to show).
    pub changelog: Vec<ChangelogVersion>,
}

impl Manifest {
    #[must_use]
    pub fn asset_for(&self, platform: &PlatformKey) -> Option<&Asset> {
        self.assets.get(platform)
    }
}

/// Why one asset of a known platform was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssetProblem {
    /// The Velopack receipt on a canonical Aurora installer is malformed.
    Velopack,
    /// `sha256` is not 64 hex digits.
    Sha256,
    /// `size` is not an integer in 1 ..= [`MAX_ASSET_SIZE`].
    Size,
    /// `name` breaks [`ASSET_NAME_PATTERN`].
    Name,
    /// `url` resolves outside the feed's origin.
    Origin,
    /// `url` is neither `https` nor `http` on a loopback host.
    Scheme,
    /// `url` is missing, unparseable or carries credentials.
    Url,
}

impl fmt::Display for AssetProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            AssetProblem::Sha256 => "sha256 is not 64 hex digits",
            AssetProblem::Size => "size is out of range",
            AssetProblem::Velopack => "Velopack receipt is invalid",
            AssetProblem::Name => "name is not a plain file name",
            AssetProblem::Origin => "url leaves the feed's origin",
            AssetProblem::Scheme => "url is neither https nor loopback http",
            AssetProblem::Url => "url is not a usable URL",
        })
    }
}

/// Why a manifest was refused. The messages never carry a URL or a value from the document.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("unsupported update manifest schema {0}")]
    UnsupportedSchema(u32),
    #[error("malformed update manifest: {0}")]
    Json(String),
    #[error("update manifest has a malformed version")]
    BadVersion,
    #[error("update manifest has a malformed commit")]
    BadCommit,
    #[error("update manifest is for another channel than its feed")]
    ChannelMismatch,
    #[error("update manifest asset for {platform}: {reason}")]
    BadAsset {
        platform: PlatformKey,
        reason: AssetProblem,
    },
}

fn json_error(error: &serde_json::Error) -> ManifestError {
    // `serde_json`'s own message can quote values from the document; keep only where it broke.
    ManifestError::Json(format!(
        "{:?} error at line {} column {}",
        error.classify(),
        error.line(),
        error.column()
    ))
}

/// The document as it is on the wire; validated into [`Manifest`] by [`parse_manifest`].
#[derive(Deserialize)]
struct RawManifest {
    channel: String,
    version: String,
    commit: String,
    #[serde(default)]
    branch: Option<String>,
    published_at: String,
    #[serde(default)]
    notes_url: Option<String>,
    #[serde(default)]
    minimum_version: Option<String>,
    assets: Map<String, Value>,
    #[serde(default)]
    changelog: Option<Value>,
}

/// Reads and validates a manifest fetched from `feed_url` for channel `expected`, applying every
/// rule of update §3.2. Unknown fields and unknown platform keys are ignored (an unknown
/// platform's asset is kept as [`PlatformKey::Other`] when it is valid and dropped otherwise);
/// an asset of a known platform that breaks a rule fails the manifest. Never panics.
pub fn parse_manifest(
    bytes: &[u8],
    feed_url: &Url,
    expected: Channel,
) -> Result<Manifest, ManifestError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| json_error(&e))?;
    let Value::Object(object) = value else {
        return Err(ManifestError::Json("the document is not an object".into()));
    };
    let schema = match object.get("schema") {
        Some(Value::Number(n)) => n
            .as_u64()
            .ok_or_else(|| ManifestError::Json("schema is not a whole number".into()))?,
        Some(_) => return Err(ManifestError::Json("schema is not a number".into())),
        None => return Err(ManifestError::Json("schema is missing".into())),
    };
    if schema != u64::from(SCHEMA_VERSION) {
        return Err(ManifestError::UnsupportedSchema(
            u32::try_from(schema).unwrap_or(u32::MAX),
        ));
    }
    let raw = RawManifest::deserialize(Value::Object(object)).map_err(|e| json_error(&e))?;

    if raw.channel != expected.as_str() {
        return Err(ManifestError::ChannelMismatch);
    }
    let version: ReleaseVersion = raw.version.parse().map_err(|_| ManifestError::BadVersion)?;
    let minimum_version = raw
        .minimum_version
        .map(|v| v.parse::<ReleaseVersion>())
        .transpose()
        .map_err(|_| ManifestError::BadVersion)?;
    let commit_ok =
        (7..=40).contains(&raw.commit.len()) && raw.commit.bytes().all(|b| b.is_ascii_hexdigit());
    if !commit_ok {
        return Err(ManifestError::BadCommit);
    }
    if OffsetDateTime::parse(&raw.published_at, &Rfc3339).is_err() {
        return Err(ManifestError::Json("published_at is not RFC 3339".into()));
    }
    let notes_url = raw.notes_url.and_then(|reference| {
        let resolved = resolve(feed_url, &reference);
        if resolved.is_err() {
            tracing::warn!("update manifest notes_url breaks the URL rules; ignored");
        }
        resolved.ok()
    });

    let mut assets = BTreeMap::new();
    for (key, value) in raw.assets {
        let platform = PlatformKey::from_wire(&key);
        match parse_asset(&value, feed_url, &key, &version, expected) {
            Ok(asset) => {
                assets.insert(platform, asset);
            }
            Err(reason) if matches!(platform, PlatformKey::Other(_)) => {
                tracing::debug!(%platform, %reason, "ignoring an unusable asset of an unknown platform");
            }
            Err(reason) => return Err(ManifestError::BadAsset { platform, reason }),
        }
    }

    Ok(Manifest {
        schema: SCHEMA_VERSION,
        channel: expected,
        version,
        commit: raw.commit.to_ascii_lowercase(),
        branch: raw.branch,
        published_at: raw.published_at,
        notes_url,
        minimum_version,
        assets,
        changelog: raw
            .changelog
            .as_ref()
            .map(parse_changelog)
            .unwrap_or_default(),
    })
}

/// Reads a manifest's `changelog` (`[{version, entries: [{kind, text, issue?}]}]`), leniently:
/// it is untrusted text to show, so anything malformed is dropped, never an error. A version
/// that is not a release version, a line without text and an issue number out of range (the
/// line stays, without it) are left out; text loses its control characters and direction
/// overrides and is cut to [`MAX_CHANGELOG_TEXT`] characters; at most
/// [`MAX_CHANGELOG_VERSIONS`] versions (the newest, each once) of at most
/// [`MAX_CHANGELOG_ENTRIES`] lines, newest version first. Never panics.
#[must_use]
pub fn parse_changelog(value: &Value) -> Vec<ChangelogVersion> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mut versions: BTreeMap<ReleaseVersion, Vec<ChangelogEntry>> = BTreeMap::new();
    for item in items {
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(version) = object
            .get("version")
            .and_then(Value::as_str)
            .and_then(|v| v.parse::<ReleaseVersion>().ok())
        else {
            continue;
        };
        let entries: Vec<ChangelogEntry> = object
            .get("entries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(parse_changelog_entry)
            .take(MAX_CHANGELOG_ENTRIES)
            .collect();
        if !entries.is_empty() {
            versions.entry(version).or_insert(entries);
        }
    }
    versions
        .into_iter()
        .rev()
        .take(MAX_CHANGELOG_VERSIONS)
        .map(|(version, entries)| ChangelogVersion { version, entries })
        .collect()
}

fn parse_changelog_entry(value: &Value) -> Option<ChangelogEntry> {
    let object = value.as_object()?;
    let text = clean_changelog_text(object.get("text")?.as_str()?)?;
    let kind = match object.get("kind").and_then(Value::as_str) {
        Some("highlight") => ChangeKind::Highlight,
        Some("fix") => ChangeKind::Fix,
        _ => ChangeKind::Other,
    };
    let issue = object
        .get("issue")
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| (1..=MAX_CHANGELOG_ISSUE).contains(n));
    Some(ChangelogEntry { kind, text, issue })
}

/// Plain text for one line: no control characters (a line break or tab is a space), no
/// invisible direction marks, isolates or overrides, Arabic letter mark, zero-width spaces or
/// joiners or byte-order mark, runs of whitespace as one space, trimmed, cut to
/// [`MAX_CHANGELOG_TEXT`] characters with "…". `None` when nothing is left.
fn clean_changelog_text(raw: &str) -> Option<String> {
    fn invisible(c: char) -> bool {
        matches!(
            c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
        )
    }
    let mut text = String::new();
    let mut count = 0;
    for word in raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !invisible(*c))
        .collect::<String>()
        .split_whitespace()
    {
        if !text.is_empty() {
            text.push(' ');
            count += 1;
        }
        text.push_str(word);
        count += word.chars().count();
        if count > MAX_CHANGELOG_TEXT {
            break;
        }
    }
    if count > MAX_CHANGELOG_TEXT {
        text = text
            .chars()
            .take(MAX_CHANGELOG_TEXT - 1)
            .collect::<String>();
        text.truncate(text.trim_end().len());
        text.push('…');
    }
    (!text.is_empty()).then_some(text)
}

fn canonical_aurora_feed(feed_url: &Url, channel: Channel) -> Option<AuroraFeedVariant> {
    if feed_url.scheme() != "https"
        || feed_url.host_str() != Some("github.com")
        || feed_url.port_or_known_default() != Some(443)
        || !feed_url.username().is_empty()
        || feed_url.password().is_some()
        || feed_url.query().is_some()
        || feed_url.fragment().is_some()
    {
        return None;
    }

    let standard = format!(
        "/nueidris/flaxative/releases/download/update-feed/{}.json",
        channel.as_str()
    );
    if feed_url.path() == standard {
        return Some(AuroraFeedVariant::Standard);
    }

    if channel == Channel::Nightly
        && feed_url.path()
            == "/nueidris/flaxative/releases/download/update-feed-preview/nightly.json"
    {
        return Some(AuroraFeedVariant::Preview);
    }

    None
}

fn is_aurora_setup_candidate(name: &str) -> bool {
    name.starts_with("Aurora-") && name.ends_with("-win-x64-Setup.exe")
}

fn parse_aurora_velopack(
    value: Option<&Value>,
    name: &str,
    url: &Url,
    feed_variant: AuroraFeedVariant,
    manifest_version: &ReleaseVersion,
    channel: Channel,
) -> Result<Option<VelopackReceipt>, AssetProblem> {
    let release_version = manifest_version.to_string();
    let pack_version = manifest_version.velopack_version();
    let (asset_prefix, package_id) = match feed_variant {
        AuroraFeedVariant::Standard => ("Aurora", "AuroraFluxer"),
        AuroraFeedVariant::Preview => ("Aurora-Preview", "AuroraFluxerPreview"),
    };

    let expected_name = format!("{asset_prefix}-{release_version}-win-x64-Setup.exe");
    if name != expected_name {
        return Err(AssetProblem::Velopack);
    }

    let release_prefix = match feed_variant {
        AuroraFeedVariant::Standard => "native-",
        AuroraFeedVariant::Preview => "preview-",
    };
    let expected_url = Url::parse(&format!(
        "https://github.com/nueidris/flaxative/releases/download/{release_prefix}{release_version}/{name}"
    ))
    .map_err(|_| AssetProblem::Velopack)?;
    if url != &expected_url || url.query().is_some() || url.fragment().is_some() {
        return Err(AssetProblem::Velopack);
    }

    let Some(value) = value else {
        return Ok(None);
    };
    let object = value.as_object().ok_or(AssetProblem::Velopack)?;
    let version = object
        .get("version")
        .and_then(Value::as_str)
        .ok_or(AssetProblem::Velopack)?;
    let feed = object
        .get("feed")
        .and_then(Value::as_str)
        .ok_or(AssetProblem::Velopack)?;
    let package = object
        .get("package")
        .and_then(Value::as_object)
        .ok_or(AssetProblem::Velopack)?;

    if version != pack_version
        || !matches!(feed, "releases.nightly.json" | "releases.stable.json")
        || (channel == Channel::Nightly && feed != "releases.nightly.json")
        || (feed_variant == AuroraFeedVariant::Preview && feed != "releases.nightly.json")
    {
        return Err(AssetProblem::Velopack);
    }

    let feed_channel = if feed == "releases.nightly.json" {
        "nightly"
    } else {
        "stable"
    };
    let expected_package_name = format!("{package_id}-{pack_version}-{feed_channel}-full.nupkg");

    let package_name = package
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| is_safe_name(name))
        .ok_or(AssetProblem::Velopack)?;
    let package_sha256 = package
        .get("sha256")
        .and_then(Value::as_str)
        .and_then(decode_sha256)
        .ok_or(AssetProblem::Velopack)?;
    let package_size = package
        .get("size")
        .and_then(Value::as_u64)
        .filter(|size| (1..=MAX_ASSET_SIZE).contains(size))
        .ok_or(AssetProblem::Velopack)?;

    if package_name != expected_package_name {
        return Err(AssetProblem::Velopack);
    }

    Ok(Some(VelopackReceipt {
        package_id: package_id.to_owned(),
        version: version.to_owned(),
        feed: feed.to_owned(),
        package: VelopackPackageReceipt {
            name: package_name.to_owned(),
            sha256: package_sha256,
            size: package_size,
        },
    }))
}

fn parse_asset(
    value: &Value,
    feed_url: &Url,
    platform_key: &str,
    manifest_version: &ReleaseVersion,
    channel: Channel,
) -> Result<Asset, AssetProblem> {
    let empty = Map::new();
    let object = value.as_object().unwrap_or(&empty);
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| is_safe_name(name))
        .ok_or(AssetProblem::Name)?;
    let reference = object
        .get("url")
        .and_then(Value::as_str)
        .ok_or(AssetProblem::Url)?;
    let url = resolve(feed_url, reference)?;
    let sha256 = object
        .get("sha256")
        .and_then(Value::as_str)
        .and_then(decode_sha256)
        .ok_or(AssetProblem::Sha256)?;
    let size = object
        .get("size")
        .and_then(Value::as_u64)
        .filter(|size| (1..=MAX_ASSET_SIZE).contains(size))
        .ok_or(AssetProblem::Size)?;
    let kind = AssetKind::from_wire(object.get("kind").and_then(Value::as_str).unwrap_or(""));

    let velopack = match canonical_aurora_feed(feed_url, channel) {
        Some(variant) if is_aurora_setup_candidate(name) => {
            if platform_key != "windows-x86_64" || kind != AssetKind::Velopack {
                return Err(AssetProblem::Velopack);
            }
            parse_aurora_velopack(
                object.get("velopack"),
                name,
                &url,
                variant,
                manifest_version,
                channel,
            )?
        }
        _ => None,
    };

    Ok(Asset {
        name: name.to_owned(),
        url,
        sha256,
        size,
        kind,
        velopack,
    })
}

fn is_safe_name(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}

fn decode_sha256(hex: &str) -> Option<[u8; 32]> {
    fn nibble(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, [high, low]) in out.iter_mut().zip(pairs) {
        *slot = (nibble(*high)? << 4) | nibble(*low)?;
    }
    Some(out)
}

fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Resolves `reference` against the feed URL (as the original's `resolveUpdateFeedFileUrl`) and
/// applies the URL rules: no credentials, `https` or loopback `http`, the feed's origin.
fn resolve(feed_url: &Url, reference: &str) -> Result<Url, AssetProblem> {
    let url = feed_url.join(reference).map_err(|_| AssetProblem::Url)?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(AssetProblem::Url);
    }
    let scheme_ok = match url.scheme() {
        "https" => true,
        "http" => is_loopback(&url),
        _ => false,
    };
    if !scheme_ok {
        return Err(AssetProblem::Scheme);
    }
    if url.origin() != feed_url.origin() {
        return Err(AssetProblem::Origin);
    }
    Ok(url)
}

#[cfg(test)]
mod aurora_velopack_receipt_tests {
    use super::*;
    use serde_json::json;

    const RELEASES: &str = "https://github.com/nueidris/flaxative/releases/download";
    const SHA256: &str = "8739c76e681f900923b900c9df0ef75cf421d39cabb54650c4b9ad19b6a76d85";
    const WINDOWS: &str = "windows-x86_64";
    /// Release tag prefix, asset prefix and package ID.
    const STANDARD: [&str; 3] = ["native", "Aurora", "AuroraFluxer"];
    const PREVIEW: [&str; 3] = ["preview", "Aurora-Preview", "AuroraFluxerPreview"];

    fn asset([tag, prefix, package_id]: [&str; 3]) -> Value {
        let name = format!("{prefix}-2026.0105.412-win-x64-Setup.exe");
        json!({
            "name": name,
            "url": format!("{RELEASES}/{tag}-2026.0105.412/{name}"),
            "sha256": SHA256,
            "size": 100,
            "kind": "velopack",
            "velopack": {
                "version": "2026.105.412",
                "feed": "releases.nightly.json",
                "package": {
                    "name": format!("{package_id}-2026.105.412-nightly-full.nupkg"),
                    "sha256": SHA256,
                    "size": 22
                }
            }
        })
    }

    fn parse(
        feed: &str,
        channel: Channel,
        platform: &str,
        asset: &Value,
    ) -> Result<Option<VelopackReceipt>, AssetProblem> {
        let feed = Url::parse(feed).unwrap();
        let version = "2026.0105.412".parse().unwrap();
        parse_asset(asset, &feed, platform, &version, channel).map(|asset| asset.velopack)
    }

    #[test]
    fn canonical_feed_selects_variant_and_requires_its_exact_installer_route() {
        let nightly = format!("{RELEASES}/update-feed/nightly.json");
        let stable = format!("{RELEASES}/update-feed/stable.json");
        let preview = format!("{RELEASES}/update-feed-preview/nightly.json");
        for (feed, channel, names) in [
            (&nightly, Channel::Nightly, STANDARD),
            (&stable, Channel::Stable, STANDARD),
            (&preview, Channel::Nightly, PREVIEW),
        ] {
            let receipt = parse(feed, channel, WINDOWS, &asset(names))
                .unwrap()
                .unwrap();
            assert_eq!(receipt.package_id, names[2]);
            assert_eq!(receipt.version, "2026.105.412");
            assert_eq!(receipt.package.size, 22);
        }

        let refused = Err(AssetProblem::Velopack);
        for (feed, names) in [(&nightly, PREVIEW), (&preview, STANDARD)] {
            let result = parse(feed, Channel::Nightly, WINDOWS, &asset(names));
            assert_eq!(result, refused);
        }
        let result = parse(&nightly, Channel::Nightly, "linux-x86_64", &asset(STANDARD));
        assert_eq!(result, refused);
        let setup = "Aurora-2026.0105.412-win-x64-Setup.exe";
        for (key, value) in [
            ("kind", "exe".to_owned()),
            ("name", "Aurora-2026.0105.411-win-x64-Setup.exe".to_owned()),
            ("url", format!("{RELEASES}/native-2026.0105.411/{setup}")),
            (
                "url",
                format!("{RELEASES}/native-2026.0105.412/{setup}?x=1"),
            ),
        ] {
            let mut asset = asset(STANDARD);
            asset[key] = json!(value);
            let result = parse(&nightly, Channel::Nightly, WINDOWS, &asset);
            assert_eq!(result, refused);
        }
    }

    #[test]
    fn historical_feed_and_missing_aurora_receipt_are_untrusted_but_readable() {
        let mut missing = asset(STANDARD);
        missing.as_object_mut().unwrap().remove("velopack");
        let nightly = format!("{RELEASES}/update-feed/nightly.json");
        let result = parse(&nightly, Channel::Nightly, WINDOWS, &missing);
        assert_eq!(result, Ok(None));

        let mut relative = asset(STANDARD);
        relative["url"] = json!("Setup.exe");
        for (feed, channel) in [
            (
                "https://git.forked.io/charles/fluxer-native/latest.json".to_owned(),
                Channel::Nightly,
            ),
            (
                "https://github.com/other/flaxative/releases/download/update-feed/nightly.json"
                    .to_owned(),
                Channel::Nightly,
            ),
            (format!("{nightly}?x=1"), Channel::Nightly),
            (nightly.clone(), Channel::Stable),
            (
                format!("{RELEASES}/update-feed-preview/stable.json"),
                Channel::Stable,
            ),
        ] {
            let result = parse(&feed, channel, WINDOWS, &relative);
            assert_eq!(result, Ok(None));
        }
    }

    #[test]
    fn another_scheme_host_or_port_is_refused() {
        for origin in [
            "http://github.com",
            "https://github.com:444",
            "https://github.com.example",
        ] {
            let feed = format!("{RELEASES}/update-feed/nightly.json")
                .replace("https://github.com", origin);
            let result = parse(&feed, Channel::Nightly, WINDOWS, &asset(STANDARD));
            assert_eq!(result, Err(AssetProblem::Origin));
        }
    }

    #[test]
    fn malformed_canonical_receipts_are_rejected() {
        let nightly = format!("{RELEASES}/update-feed/nightly.json");
        for (field, value) in [
            ("/velopack", json!("receipt")),
            ("/velopack/version", json!("2026.105.411")),
            ("/velopack/version", json!("2026.0105.412")),
            ("/velopack/feed", json!("releases.other.json")),
            ("/velopack/package", Value::Null),
            (
                "/velopack/package/name",
                json!("OtherApp-2026.105.412-nightly-full.nupkg"),
            ),
            (
                "/velopack/package/name",
                json!("../AuroraFluxer-2026.105.412-nightly-full.nupkg"),
            ),
            ("/velopack/package/sha256", json!("bad")),
            ("/velopack/package/size", json!(0)),
            ("/velopack/package/size", json!(MAX_ASSET_SIZE + 1)),
        ] {
            let mut asset = asset(STANDARD);
            *asset.pointer_mut(field).unwrap() = value;
            let result = parse(&nightly, Channel::Nightly, WINDOWS, &asset);
            assert_eq!(result, Err(AssetProblem::Velopack), "{field}");
        }

        let mut stable = asset(STANDARD);
        stable["velopack"]["feed"] = json!("releases.stable.json");
        stable["velopack"]["package"]["name"] =
            json!("AuroraFluxer-2026.105.412-stable-full.nupkg");
        let result = parse(&nightly, Channel::Nightly, WINDOWS, &stable);
        assert_eq!(result, Err(AssetProblem::Velopack));
    }
}
