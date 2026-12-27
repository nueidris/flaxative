//! The per-community profile (Community profiles, #1092; spec §5, §8.1): the scope Settings →
//! Profile edits, the community's draft and its picture choices, the load and the save.
//!
//! Community profiles plan Task 4 lands the types and the actions; Task 5 gives the draft its
//! rules and its request ([`draft`]); Task 6 the reducer (`reduce`): the scope, the load,
//! the save and the changes from elsewhere.
//!
//! Nothing here is logged with its content (spec §7): the `Debug` of every type of this
//! module shows the length of a text, never the text, and a picked file only as
//! `<file, N bytes>`, never its name or its path.

pub mod draft;
pub(crate) mod reduce;

use std::fmt;

use fluxer_proto::Snowflake;

use super::{ImageNotice, TextLen};
use crate::admin::form::{Form, ImageValue, Rebase, rebase_fields};
use crate::chat::port::FileRef;
use crate::ids::EffectId;

/// The toast of a community save (`MyProfileTab.tsx:93-96`).
pub const COMMUNITY_PROFILE_UPDATED: &str = "Community profile updated";
/// Flaxative's own: the save succeeded but the server left the avatar as it was
/// ([`draft::avatar_dropped`]). Under the avatar, and the toast in place of
/// [`COMMUNITY_PROFILE_UPDATED`].
pub const COMMUNITY_AVATAR_NOT_CHANGED: &str = "Your community avatar wasn't changed. This \
     instance may not support community avatars for your account.";

/// Which profile Settings → Profile edits (spec §5.1): the global one, or the user's profile
/// in one community.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProfileScope {
    #[default]
    Global,
    Community(Snowflake),
}

/// One of the three choices of a community picture (spec §3.3, §5.4), without its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AssetMode {
    /// "Use global profile".
    Inherit,
    /// "Use custom image".
    Custom,
    /// "Don't show".
    Unset,
}

/// A community picture (spec §5.4): the global one, the community's own (the server's hash
/// or a file just picked), or none (the member's `*_UNSET` flag). `Debug` shows a picked
/// file as `<file, N bytes>`.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum AssetChoice {
    #[default]
    Inherit,
    Custom(ImageValue),
    Unset,
}

impl AssetChoice {
    /// The choice without its picture.
    #[must_use]
    pub fn mode(&self) -> AssetMode {
        match self {
            Self::Inherit => AssetMode::Inherit,
            Self::Custom(_) => AssetMode::Custom,
            Self::Unset => AssetMode::Unset,
        }
    }
}

impl fmt::Debug for AssetChoice {
    /// A picked file as its size, never its name or path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inherit => f.write_str("Inherit"),
            Self::Unset => f.write_str("Unset"),
            Self::Custom(ImageValue::Server(hash)) => f
                .debug_tuple("Custom")
                .field(&format_args!("Server({hash:?})"))
                .finish(),
            Self::Custom(ImageValue::Picked(file)) => {
                f.debug_tuple("Custom").field(&PickedFile(file)).finish()
            }
        }
    }
}

/// A picked file in `Debug` output: `<file, N bytes>`, never its name or its path (spec §7).
struct PickedFile<'a>(&'a FileRef);

impl fmt::Debug for PickedFile<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<file, {} bytes>", self.0.size)
    }
}

/// The community form's fields (spec §5.3). The texts are empty when the member has none.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CommunityDraft {
    /// The community nickname.
    pub nick: String,
    pub pronouns: String,
    pub bio: String,
    /// `0xRRGGBB`; `None` is the global one.
    pub accent_color: Option<u32>,
    pub avatar: AssetChoice,
    pub banner: AssetChoice,
}

impl Rebase for CommunityDraft {
    fn rebase(&mut self, old: &Self, new: &Self) {
        rebase_fields!(self, old, new; nick, pronouns, bio, accent_color, avatar, banner);
    }
}

impl fmt::Debug for CommunityDraft {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommunityDraft")
            .field("nick", &TextLen(&self.nick))
            .field("pronouns", &TextLen(&self.pronouns))
            .field("bio", &TextLen(&self.bio))
            .field("accent_color", &self.accent_color)
            .field("avatar", &self.avatar)
            .field("banner", &self.banner)
            .finish()
    }
}

/// The community's profile, asked for when the scope is chosen (spec §5.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommunityLoad {
    /// `FetchProfile { guild_id: Some(..) }` is out.
    Loading(EffectId),
    Ready,
    /// "Your community profile couldn't be loaded." with "Try again".
    Failed,
}

/// A community save's refusal field by field, as [`FieldErrors`](super::FieldErrors) does
/// for the global form.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CommunityFieldErrors {
    pub nick: Option<String>,
    pub pronouns: Option<String>,
    pub bio: Option<String>,
    pub accent_color: Option<String>,
    pub avatar: Option<String>,
    pub banner: Option<String>,
}

impl fmt::Debug for CommunityFieldErrors {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn len(text: &Option<String>) -> Option<TextLen<'_>> {
            text.as_deref().map(TextLen)
        }
        f.debug_struct("CommunityFieldErrors")
            .field("nick", &len(&self.nick))
            .field("pronouns", &len(&self.pronouns))
            .field("bio", &len(&self.bio))
            .field("accent_color", &len(&self.accent_color))
            .field("avatar", &len(&self.avatar))
            .field("banner", &len(&self.banner))
            .finish()
    }
}

/// The community form of the scope's community (spec §8.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommunityEdit {
    pub guild_id: Snowflake,
    pub load: CommunityLoad,
    /// The form, once the profile has come.
    pub form: Option<Form<CommunityDraft>>,
    /// The save that is out.
    pub write: Option<EffectId>,
    /// One `GUILD_MEMBER_UPDATE` for the own member of this community is still due as the
    /// echo of this form's last save (spec §5.7): set when the save goes out (the server
    /// dispatches it before it answers, so it may come first), cleared when it comes, while
    /// the save is out or after, and when the save fails. Any other update of the own member
    /// here is a change from elsewhere.
    pub echo_due: bool,
    /// The server's refusal of the last save, under the fields it names.
    pub errors: CommunityFieldErrors,
    /// A picked image that was refused.
    pub notice: Option<ImageNotice>,
}

/// One field of the community form (spec §8.1). `AvatarMode(Custom)` and
/// `BannerMode(Custom)` change nothing in the store: the page opens the source picker, and
/// the picture's arrival is `Avatar(file)` / `Banner(file)` (plan Decision 5).
#[derive(Clone, PartialEq, Eq)]
pub enum CommunityField {
    /// As typed.
    Nick(String),
    /// As typed.
    Pronouns(String),
    /// As typed.
    Bio(String),
    /// A colour, or (`None`) back to the global one.
    AccentColor(Option<u32>),
    AvatarMode(AssetMode),
    BannerMode(AssetMode),
    /// A picked avatar (cropped or as picked).
    Avatar(FileRef),
    /// A picked banner.
    Banner(FileRef),
}

impl fmt::Debug for CommunityField {
    /// Lengths, never the texts; a file as `<file, N bytes>` (no name, no path).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nick(text) => f.debug_tuple("Nick").field(&TextLen(text)).finish(),
            Self::Pronouns(text) => f.debug_tuple("Pronouns").field(&TextLen(text)).finish(),
            Self::Bio(text) => f.debug_tuple("Bio").field(&TextLen(text)).finish(),
            Self::AccentColor(color) => f.debug_tuple("AccentColor").field(color).finish(),
            Self::AvatarMode(mode) => f.debug_tuple("AvatarMode").field(mode).finish(),
            Self::BannerMode(mode) => f.debug_tuple("BannerMode").field(mode).finish(),
            Self::Avatar(file) => f.debug_tuple("Avatar").field(&PickedFile(file)).finish(),
            Self::Banner(file) => f.debug_tuple("Banner").field(&PickedFile(file)).finish(),
        }
    }
}
