//! Settings → Profile, the panel of section `profile-customization` (Profile spec §7, §8 "The
//! page" and "The preview"; `MP/MyProfileTab.tsx:798-976`, `MyProfileTab.module.css`, the
//! uploaders of `MP/my_profile_tab/`).
//!
//! ```text
//! Profile customization
//! Edit your profile appearance and see a live preview
//!
//!  Username                                  +--------------------------+
//!    charlie              [Change username]  | banner / accent colour   |
//!  Display name                              | (avatar)                 |
//!    [ Charlie                           ]   | Charlie                  |
//!  Pronouns                                  | charlie · they/them      |
//!    [                                   ]   | bio …                    |
//!  Avatar                                    +--------------------------+
//!    [Change avatar] [Remove avatar]
//!  Banner
//!    [Change banner] [Remove banner]     or: Profile banners are not enabled on this instance.
//!  Accent color
//!    [#4641D9         ✎]
//!    Customizes the border and banner color on your profile
//!  About me                                                         317
//!    [ multi-line                        ]
//!    You can use links, emoji, and Markdown.
//! ```
//!
//! The form and the preview are side by side (the preview at the right edge) while the
//! window is at least 1024 px wide, stacked below that, the preview centred
//! (`.contentLayout`, `.previewColumn`). What the fields show is the store's
//! (`selectors::profile_edit::page`); every change is a `ProfileAction::Edit` for it, and
//! nothing is sent before the bar's "Save changes".
//!
//! "Change avatar" / "Change banner" open the source picker (`AssetSourceModal.tsx`, #1097):
//! "Upload a file" takes the file dialog through the shell ([`Outcome::Pick`], the injected
//! `Dialogs` and `LocalFiles`, as the community Overview does); where the instance has GIFs,
//! the GIF provider's card opens "Choose a GIF", whose pick the shell downloads from the media
//! host ([`Outcome::Download`]) and hands back as a read file. A picked image the account
//! may upload is read ([`Outcome::Read`]) for its picture: an avatar opens the crop step
//! ("Crop avatar", round, at most 1024 px, `AssetCropModal.tsx` for `AssetType.AVATAR`), a
//! banner its own ("Crop profile banner", 17:6, at most 2048 × 723, `AssetType.PROFILE_BANNER`,
//! #1096); "Save avatar" / "Save banner" hands the PNG to the shell to be named
//! ([`Outcome::Keep`]) and "Skip cropping" takes the file as picked. A GIF, APNG or animated
//! WebP (told by its bytes, not its name: `LocalFiles::describe` takes the type from the
//! extension first, so a GIF named `.png` is `image/png`, spec §15) is offered the crop too
//! where the account may send it: its save crops every frame on a thread of its own
//! ([`Outcome::CropAnimated`], `dms::animated_crop`), the button saying "Preparing" then
//! "Cropping 42%", and the GIF is named by the shell ([`Outcome::KeepGif`]); a failure says
//! why in "Couldn't crop image". An animated avatar without the grant, an SVG and a file the
//! store will refuse go into the draft as picked; the store checks them and the refusal shows
//! as the original's alert ("Couldn't upload avatar", …). The pictures of picked files stay
//! here and are drawn by the preview card ([`pictures`]); they never enter the store.
//!
//! On a server with member cosmetics the page ends with the "Name style" card (member
//! cosmetics plan Task 30, spec §5.8): the banner and font picker (`cosmetics_picker`) for
//! every community at once, whose "Use in all my communities" sends what was picked
//! (`UserAction::CosmeticsEverywhere`); opening the tab has the store fetch what it lists
//! (`UserAction::OpenCosmeticsPicker`). Without the capability it is not drawn.
//!
//! The preview is the profile popout's card over `selectors::profile_edit::preview`, its
//! buttons inert. When the tab opens, the own profile is fetched once ([`sync`]) for what the
//! user object does not carry; until it arrives the card shows the user object.
//!
//! Above the section, "Profile type" (Community profiles 10, #1092; spec §3.1, §9.2;
//! `MP/my_profile_tab/ProfileTypeSelector.tsx`): a searchable select of "Global profile" and
//! the user's communities in the rail's order, each with its icon or its acronym
//! (`selectors::profile_edit::scope_row`), greyed and shut while a form is dirty or saving.
//! Picking sends `ProfileAction::SelectScope`. In a community scope the line "You are
//! editing your per-community profile. …" is under it, the section is "Profile customization
//! for {name}", and its body is the store's `selectors::profile_edit::community`: a spinner
//! while the community's profile loads, "Your community profile couldn't be loaded." with
//! "Try again" (`ProfileAction::RetryCommunity`), or the community form beside its preview.
//! The username row, "Display name", "Profile local time", the "Badges" panel, "Community
//! tag" and "Name style" are global choices and are not drawn there (spec §5.10).
//!
//! The community form (Community profiles 11; spec §3.2, §3.3, §5.3–§5.5): "Community
//! nickname", "Pronouns", the instance's notice without per-community profiles, the avatar's
//! and the banner's three choices ("Use global profile", "Use custom image", "Don't show"),
//! "Accent color" and "About me", each edit a `ProfileAction::Community`. "Use custom image"
//! opens the same source picker, GIF provider and crop steps; the picture that comes back
//! goes to the form of the scope ([`set_image`]), and its picture to the preview card
//! ([`pictures`]).

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use flaxative_core::admin::form::ImageValue;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::profile_edit::community::{
    AssetChoice, AssetMode, CommunityField, ProfileScope,
};
use flaxative_core::profile_edit::images::BANNERS_NOT_ENABLED;
use flaxative_core::profile_edit::{
    ImageNotice, ImageSlot, ProfileAction, ProfileField, UsernameAction,
};
use flaxative_core::selectors::profile::ProfileLoad;
use flaxative_core::selectors::profile_edit::{
    self, CommunityForm, CommunityPage, ProfilePage, ScopeRow,
};
use flaxative_core::{App, SettingsTab, UserAction};
use iced::widget::image::Handle;
use iced::widget::{Column, column, container, responsive, row, text};
use iced::{Center, Fill, Length, Pixels, Shrink};

use crate::Element;
use crate::cosmetic_fonts::LoadedFonts;
use crate::screens::entity_settings::guild::overview;
use crate::screens::main::cosmetics_picker;
use crate::screens::main::dms::animated_crop::{self, Progress};
use crate::screens::main::dms::group_settings::{self, Crop, CropShape};
use crate::screens::main::expressions::gifs;
use crate::screens::main::media;
use crate::screens::main::personal_banner;
use crate::screens::main::profile_popout::{self, Pictures};
use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_MEDIUM};
use crate::theme::palette;
use crate::widgets::text_input::{error_text, field, multiline, synced};
use crate::widgets::{button as buttons, color_field, form, modal};
use flaxative_core::selectors::cosmetics::personal_card;

/// `PROFILE_CUSTOMIZATION_DESCRIPTOR` (`UserMessageDescriptors.ts:236`): the section's title.
pub const PROFILE_CUSTOMIZATION: &str = "Profile customization";
/// `EDIT_YOUR_PROFILE_APPEARANCE_AND_SEE_A_LIVE_DESCRIPTOR` (`MyProfileTab.tsx:114`).
pub const DESCRIPTION: &str = "Edit your profile appearance and see a live preview";
/// `PROFILE_TYPE_DESCRIPTOR` (`UserMessageDescriptors.ts:688`): the selector's label.
pub const PROFILE_TYPE: &str = profile_edit::PROFILE_TYPE;
/// `SWITCH_BETWEEN_YOUR_GLOBAL_PROFILE_AND_PER_COMMUNITY_DESCRIPTOR`
/// (`MyProfileIndex.ts:100-103`): the search row's description of "Profile type".
pub const PROFILE_TYPE_DESCRIPTION: &str =
    "Switch between your global profile and per-community profiles";
/// `COMMUNITY_NICKNAME_DESCRIPTOR` (`MyProfileTab.tsx:840-862`): the community form's first
/// field, and its search row.
pub const COMMUNITY_NICKNAME: &str = "Community nickname";
/// `CHANGE_YOUR_NICKNAME_FOR_A_COMMUNITY_PROFILE_DESCRIPTOR` (`MyProfileIndex.ts:108-111`):
/// the search row's description of "Community nickname".
pub const COMMUNITY_NICKNAME_DESCRIPTION: &str = "Change your nickname for a community profile";
/// `THIS_NICKNAME_WILL_ONLY_BE_VISIBLE_IN_THIS_COMMUNITY_DESCRIPTOR` (`MyProfileTab.tsx:855-860`):
/// the community nickname's footer.
pub const NICKNAME_FOOTER: &str = "This nickname will only be visible in this community";
/// `YOU_CAN_T_CHANGE_YOUR_NICKNAME_HERE_DESCRIPTOR` (`MyProfileTab.tsx:146-153, 855-860`): its
/// footer without `CHANGE_NICKNAME` (or timed out), the field greyed.
pub const NICKNAME_NOT_ALLOWED: &str = "You can't change your nickname here";
/// The three choices of a community picture (`UserMessageDescriptors.ts:663-675`,
/// `AvatarUploader.tsx:337-357`, `BannerUploader.tsx:133-152`).
pub const USE_GLOBAL_PROFILE: &str = "Use global profile";
pub const USE_CUSTOM_IMAGE: &str = "Use custom image";
pub const DONT_SHOW: &str = "Don't show";
/// The avatar's choices' descriptions, in the order "Use global profile", "Use custom image",
/// "Don't show" (`AvatarUploader.tsx:30-42`).
pub const AVATAR_MODE_DESCRIPTIONS: [&str; 3] = [
    "Show your global profile avatar in this community",
    "Upload a custom avatar for this community",
    "Show default avatar, ignoring your global profile",
];
/// The banner's (`BannerUploader.tsx:52-70`).
pub const BANNER_MODE_DESCRIPTIONS: [&str; 3] = [
    "Show your global profile banner in this community",
    "Upload a custom banner for this community",
    "Show accent color only, ignoring your global profile",
];
/// The notice without per-community profiles.
pub const NOT_ENABLED_NOTICE: &str = profile_edit::NOT_ENABLED_NOTICE;
/// Under the avatar's choices of an account that may not set a new one.
pub const CONFIRM_EMAIL_FOR_COMMUNITY_AVATAR: &str =
    profile_edit::CONFIRM_EMAIL_FOR_COMMUNITY_AVATAR;

/// `PROFILE_CUSTOMIZATION_FOR_DESCRIPTOR` (`MyProfileTab.tsx:121-124`): the section's title
/// in a community scope, "Profile customization" in the global one.
#[must_use]
pub fn customization_title(guild_name: Option<&str>) -> String {
    match guild_name {
        Some(name) => format!("{PROFILE_CUSTOMIZATION} for {name}"),
        None => PROFILE_CUSTOMIZATION.to_owned(),
    }
}
/// `MyProfileTabUsernameSection.tsx:74`.
pub const USERNAME: &str = "Username";
/// `MyProfileTabUsernameSection.tsx:101`.
pub const CHANGE_USERNAME: &str = flaxative_core::profile_edit::username::CHANGE_USERNAME;
/// `DISPLAY_NAME_DESCRIPTOR` (`UserMessageDescriptors.ts:251`).
pub const DISPLAY_NAME: &str = "Display name";
/// `PRONOUNS_DESCRIPTOR` (`SharedDescriptors.ts:787`).
pub const PRONOUNS: &str = "Pronouns";
/// `AvatarUploader.tsx:423, 433, 443`.
pub const AVATAR: &str = "Avatar";
pub const CHANGE_AVATAR: &str = "Change avatar";
pub const REMOVE_AVATAR: &str = "Remove avatar";
/// `BannerUploader.tsx:342, 354, 365`.
pub const BANNER: &str = "Banner";
pub const CHANGE_BANNER: &str = "Change banner";
pub const REMOVE_BANNER: &str = "Remove banner";
/// `ACCENT_COLOR_DESCRIPTOR` (`UserMessageDescriptors.ts:659`).
pub const ACCENT_COLOR: &str = "Accent color";
/// `CUSTOMIZES_THE_BORDER_AND_BANNER_COLOR_ON_YOUR_DESCRIPTOR` (`AccentColorPicker.tsx:14`).
pub const ACCENT_COLOR_DESCRIPTION: &str = "Customizes the border and banner color on your profile";
/// `DEFAULT_PROFILE_ACCENT_COLOR` (`AccentColorPicker.tsx:11`): what the field shows while
/// the accent colour is the default (`null`).
pub const DEFAULT_ACCENT_COLOR: u32 = 0x0046_41D9;
/// `ABOUT_ME_DESCRIPTOR` (`UserMessageDescriptors.ts:679`): the bio's label.
pub const ABOUT_ME: &str = "About me";
/// `DOC_I_M_FROM_THE_FUTURE_I_CAME_DESCRIPTOR` (`UserMessageDescriptors.ts:130`): the bio's
/// placeholder.
pub const BIO_PLACEHOLDER: &str = "Doc, I'm from the future. I came here in a time machine that you invented. Now, I need your help to get back to the year 1985.";
/// `BioEditor.tsx:289`: the line under the bio.
pub const BIO_DESCRIPTION: &str = "You can use links, emoji, and Markdown.";
/// `CROP_AVATAR_TITLE_DESCRIPTOR`, `AVATAR_CROP_DESCRIPTION_DESCRIPTOR` with the avatar's
/// recommended minimum (256 × 256), `SAVE_AVATAR_DESCRIPTOR` (`AssetCropModal.tsx:35, 68,
/// 115`).
pub const CROP_TITLE: &str = "Crop avatar";
pub const CROP_DESCRIPTION: &str = "Drag to reposition your avatar and use the scroll wheel or pinch to zoom. The recommended minimum size is 256×256 pixels.";
pub const SAVE_AVATAR: &str = "Save avatar";
/// `CROP_PROFILE_BANNER_TITLE_DESCRIPTOR`, `PROFILE_BANNER_CROP_DESCRIPTION_DESCRIPTOR` with
/// the banner's recommended minimum (680 × 240), `SAVE_BANNER_DESCRIPTOR`
/// (`AssetCropModal.tsx:53, 98, 123`; #1096).
pub const CROP_BANNER_TITLE: &str = "Crop profile banner";
pub const CROP_BANNER_DESCRIPTION: &str = "Drag to reposition your banner and use the scroll wheel or pinch to zoom. The recommended minimum size is 680×240 pixels (17:6).";
pub const SAVE_BANNER: &str = "Save banner";
/// `AVATAR_RECOMMENDED_SIZE_LABEL`, `BANNER_MINIMUM_SIZE_LABEL`, `BANNER_ASPECT_RATIO_LABEL`
/// (`I18nDisplayConstants.ts:73-75`): the source picker's hints (#1097).
pub const AVATAR_RECOMMENDED_SIZE: &str = "512×512px";
pub const BANNER_MINIMUM_SIZE: &str = "680×240px";
pub const BANNER_ASPECT_RATIO: &str = "17:6";
/// `FAILED_TO_CROP_AVATAR_PLEASE_TRY_AGAIN_DESCRIPTOR`,
/// `FAILED_TO_CROP_BANNER_PLEASE_TRY_AGAIN_DESCRIPTOR`: the crop error's fallback body.
pub const CROP_AVATAR_FAILED: &str = "Failed to crop avatar. Try again.";
pub const CROP_BANNER_FAILED: &str = "Failed to crop banner. Try again.";
/// The member cosmetics card (spec §5.8, the plan's strings).
pub const NAME_STYLE: &str = "Name style";
pub const USE_IN_ALL_MY_COMMUNITIES: &str = "Use in all my communities";
/// Profile local time (#1094; `MP/my_profile_tab/TimezoneProfileSettings.tsx`): the row's
/// title and line, its button, and the modal's strings ("Fluxer" is the instance's product
/// name, `RuntimeConfig.productName`).
pub const PROFILE_LOCAL_TIME: &str = "Profile local time";
pub const LOCAL_TIME_SUMMARY: &str = "Set your time zone once so Fluxer can keep your UTC offset \
                                      current when daylight saving time changes. Other people \
                                      can only see your UTC offset, not your exact time zone \
                                      identifier.";
pub const EDIT_LOCAL_TIME: &str = "Edit profile local time";
pub const TIME_ZONE: &str = "Time zone";
pub const SEARCH_TIME_ZONES: &str = "Search time zones";
pub const NOT_SET: &str = "Not set";
pub const TIME_ZONE_HELP: &str =
    "Choose the time zone Fluxer uses to calculate your UTC offset for profile local time.";
pub const TIME_ZONE_PRIVACY_NOTE: &str = "Other people can only see your current UTC offset when \
     you choose to share profile local time. They do not see your exact time zone identifier, \
     such as America/New_York. Fluxer stores that identifier only so the offset can update \
     automatically when daylight saving time changes.";
pub const EVERYONE: &str = "Everyone";
pub const EVERYONE_DESCRIPTION: &str =
    "Allow anyone who can view your full profile to see your local time";
pub const FRIENDS: &str = "Friends";
pub const FRIENDS_DESCRIPTION: &str = "Allow your friends to see your local time";
pub const COMMUNITY_MEMBERS: &str = "Community members";
pub const COMMUNITY_MEMBERS_DESCRIPTION: &str =
    "Allow members from communities you're in to see your local time";
/// The refused-image alert's button, as the community Overview's alert.
pub const CLOSE: &str = crate::screens::main::message_actions::confirm::CLOSE;

/// `.contentLayout`'s media query: side by side from a 1024 px window. The panel is the
/// window less the navigation and the content's gutters, at most the content's width: it is
/// at least this wide exactly when the window is at least 1024 px.
pub const WIDE_FROM: f32 = 1024.0 - super::nav::WIDTH - 2.0 * super::CONTENT_GUTTER;
/// `.contentLayout { gap: 1.5rem }` stacked; `.formColumn { gap: 1.5rem }`.
const STACKED_GAP: f32 = 24.0;
const ROWS_GAP: f32 = 24.0;
/// `.contentLayout { gap: clamp(2rem, 3vw, 3.5rem) }` side by side.
const WIDE_GAP_MIN: f32 = 32.0;
const WIDE_GAP_MAX: f32 = 56.0;
/// The uploaders' `.label { margin-bottom: 0.5rem; font-weight: 500; font-size: 0.875rem }`
/// and `.buttonGroup { gap: 0.5rem; margin-bottom: 0.75rem }`.
const LABEL_SIZE: f32 = 14.0;
const LABEL_LINE_HEIGHT: f32 = 20.0;
const LABEL_GAP: f32 = 8.0;
const BUTTONS_GAP: f32 = 8.0;
const BUTTONS_BOTTOM: f32 = 12.0;
/// Between the username and "Change username".
const NAME_GAP: f32 = 16.0;
/// `Button small`: 2rem high.
const SMALL_BUTTON: f32 = 32.0;
/// `.description { font-size: 0.875rem }`, `.inputFooter`.
const NOTE_SIZE: f32 = 14.0;
const NOTE_LINE_HEIGHT: f32 = 19.0;
/// `BioEditor.module.css`: `.editor [data-channel-textarea] { min-height: 6.25rem }` (four
/// 20 px lines and the padding); `.description { margin-top: 0.5rem }`.
const BIO_ROWS: u16 = 4;
const BIO_DESCRIPTION_GAP: f32 = 8.0;
/// `CharacterCounter.module.css`: `.counter { 0.75rem / 1rem }`, in the danger colour under
/// 50 left (`isNearingLimit`).
const COUNTER_SIZE: f32 = 12.0;
const COUNTER_LINE_HEIGHT: f32 = 16.0;
const COUNTER_NEAR: i64 = 50;

/// A picked file the shell reads ([`Outcome::Read`]) and hands back as [`Message::Read`].
#[derive(Clone, PartialEq, Eq)]
pub struct ReadRequest {
    pub slot: ImageSlot,
    pub file: FileRef,
    pub path: PathBuf,
    /// Read at most this many bytes (the account's `avatar_max_size`).
    pub max: usize,
}

impl fmt::Debug for ReadRequest {
    /// The slot and the file's id: no name, no path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadRequest")
            .field("slot", &self.slot)
            .field("file", &self.file.id)
            .field("max", &self.max)
            .finish_non_exhaustive()
    }
}

/// The crop step of a picked avatar or banner.
#[derive(Clone, PartialEq)]
pub struct AvatarCrop {
    pub crop: Crop,
    /// The picture it is for: the avatar (round) or the banner (17:6, #1096).
    pub slot: ImageSlot,
    /// The pick.
    pub file: FileRef,
    /// Its picture as read: the preview after "Skip cropping".
    picture: Handle,
    /// The pick's bytes when it is animated: "Save" crops every frame (#1096).
    animated: Option<Arc<Vec<u8>>>,
    /// The animated crop under way, and where it is.
    pub busy: Option<Progress>,
}

impl AvatarCrop {
    /// The pick is animated: "Save" crops every frame into a GIF.
    #[must_use]
    pub fn is_animated(&self) -> bool {
        self.animated.is_some()
    }
}

impl fmt::Debug for AvatarCrop {
    /// The pick's id: no name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AvatarCrop")
            .field("crop", &self.crop)
            .field("slot", &self.slot)
            .field("file", &self.file.id)
            .field("animated", &self.animated.as_ref().map(|bytes| bytes.len()))
            .field("busy", &self.busy)
            .finish_non_exhaustive()
    }
}

/// What the page keeps between frames: the crop step, the pictures of the picked files and
/// whether the own profile was asked for since the tab opened.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// "Crop avatar" or "Crop profile banner", while open.
    pub crop: Option<AvatarCrop>,
    /// The picture of "Save avatar" or "Save banner", until the shell names its file.
    cropped: Option<(ImageSlot, Handle)>,
    /// "Couldn't crop image": why the animated crop failed (#1096).
    pub crop_error: Option<String>,
    /// "Change avatar" / "Change banner": the source picker, while open (#1097).
    pub source: Option<ImageSlot>,
    /// "Choose a GIF", while open: the picture it is for, and its picker.
    pub gif: Option<(ImageSlot, gifs::State)>,
    /// "Couldn't upload avatar" / "Couldn't upload banner" with "That image is invalid. Try
    /// another one.": the GIF chosen could not be had.
    pub gif_failed: Option<ImageSlot>,
    /// The pictures of picked files, by file id.
    previews: HashMap<u64, Handle>,
    /// The own profile was asked for since the tab opened.
    fetched: bool,
    /// The "Name style" card's draft (member cosmetics).
    pub name_style: cosmetics_picker::State,
    /// The picker's lists were asked for since the tab opened.
    name_style_fetched: bool,
    /// The "Your banner" card of the "Name style" card (personal name banners, Task 8).
    pub your_banner: personal_banner::State,
    /// The account the draft and `name_style_fetched` belong to (its server and user): the
    /// state is window-wide, so when the window shows another account both start over, and
    /// one account's banner is never sent to another's server.
    name_style_owner: Option<(url::Url, fluxer_proto::Snowflake)>,
    /// "Profile local time"'s modal is open (#1094).
    pub local_time: bool,
}

impl State {
    /// The picture of a picked file, once read.
    #[must_use]
    pub fn preview(&self, file_id: u64) -> Option<&Handle> {
        self.previews.get(&file_id)
    }
}

/// What the user did on the page, and what the shell answered.
#[derive(Clone, PartialEq)]
pub enum Message {
    GlobalName(String),
    Pronouns(String),
    Bio(String),
    /// A colour typed or picked.
    AccentColor(u32),
    /// The colour picker's "Reset": back to the default (`null`).
    AccentReset,
    /// "Change avatar", "Change banner": the source picker (#1097).
    Change(ImageSlot),
    /// The source picker's "Upload a file": the open dialog.
    UploadFile,
    /// The source picker's "x".
    CloseSource,
    /// The source picker's GIF card: "Choose a GIF".
    ChooseGif,
    /// What the user did in "Choose a GIF"'s picker.
    Gif(gifs::Message),
    /// "Choose a GIF"'s "x".
    CloseGif,
    /// The chosen GIF could not be downloaded or kept.
    GifFailed(ImageSlot),
    /// "Close" on "That image is invalid. Try another one.".
    DismissGifFailed,
    /// "Remove avatar", "Remove banner".
    Remove(ImageSlot),
    /// The file the open dialog answered with, as `LocalFiles` names it (`None`:
    /// cancelled).
    Picked(ImageSlot, Option<FileRef>),
    /// The picked file was read (`None`: it could not be).
    Read {
        slot: ImageSlot,
        file: FileRef,
        bytes: Option<Arc<Vec<u8>>>,
    },
    /// The crop step.
    Crop(group_settings::Message),
    /// The shell named the cropped PNG (or GIF).
    Cropped(FileRef),
    /// The animated crop of the pick `file_id` moved on (#1096).
    CropProgress {
        file_id: u64,
        progress: Progress,
    },
    /// "Close" on "Couldn't crop image".
    DismissCropError,
    /// "Close" on the refused-image alert.
    DismissNotice,
    /// "Change username".
    ChangeUsername,
    /// Anything the preview card sends: its buttons do nothing.
    Preview,
    /// The "Name style" card (member cosmetics).
    NameStyle(cosmetics_picker::Message),
    /// Its "Your banner" card (personal name banners).
    YourBanner(personal_banner::Message),
    /// "Community tag" (#1530): wear this community's tag (`None`: none).
    WearTag(Option<fluxer_proto::Snowflake>),
    /// "Edit profile local time" (#1094).
    OpenLocalTime,
    /// The local time modal's X, Escape or backdrop.
    CloseLocalTime,
    /// A time zone picked, or (`None`) "Not set".
    TimeZone(Option<String>),
    /// A switch of the local time modal: this `ProfileFieldPrivacyFlags` bit on or off.
    LocalTimePrivacy(u32, bool),
    /// A badge's switch: shown to other people or not (#1095).
    BadgeShown(String, bool),
    /// A badge variant's switch.
    BadgeVariant(flaxative_core::profile_edit::badges::BadgeVariant, bool),
    /// "Try again" of the badges.
    RetryBadges,
    /// "Profile type": edit this profile (Community profiles 10, #1092).
    Scope(ProfileScope),
    /// "Try again" of a community profile that could not be loaded.
    RetryCommunity,
    /// The community form (Community profiles 11): "Community nickname" as typed.
    Nick(String),
    /// Its pronouns, as typed.
    CommunityPronouns(String),
    /// Its "About me", as typed.
    CommunityBio(String),
    /// Its accent colour, typed or picked.
    CommunityAccent(u32),
    /// The colour picker's "Reset".
    CommunityAccentReset,
    /// "Use global profile" or "Don't show" of a picture ("Use custom image" is
    /// [`Message::Change`]: the source picker).
    Mode(
        ImageSlot,
        flaxative_core::profile_edit::community::AssetMode,
    ),
}

impl fmt::Debug for Message {
    /// No text typed, no file name, no bytes: lengths and ids only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = |text: &str| format!("<{} bytes>", text.len());
        match self {
            Self::GlobalName(text) => f.debug_tuple("GlobalName").field(&len(text)).finish(),
            Self::Pronouns(text) => f.debug_tuple("Pronouns").field(&len(text)).finish(),
            Self::Bio(text) => f.debug_tuple("Bio").field(&len(text)).finish(),
            Self::AccentColor(color) => f.debug_tuple("AccentColor").field(color).finish(),
            Self::AccentReset => f.write_str("AccentReset"),
            Self::Change(slot) => f.debug_tuple("Change").field(slot).finish(),
            Self::Remove(slot) => f.debug_tuple("Remove").field(slot).finish(),
            Self::Picked(slot, file) => f
                .debug_tuple("Picked")
                .field(slot)
                .field(&file.as_ref().map(|file| file.id))
                .finish(),
            Self::Read { slot, file, bytes } => f
                .debug_struct("Read")
                .field("slot", slot)
                .field("file", &file.id)
                .field("bytes", &bytes.as_ref().map(|bytes| bytes.len()))
                .finish(),
            Self::Crop(message) => f.debug_tuple("Crop").field(message).finish(),
            Self::Cropped(file) => f.debug_tuple("Cropped").field(&file.id).finish(),
            Self::UploadFile => f.write_str("UploadFile"),
            Self::CloseSource => f.write_str("CloseSource"),
            Self::ChooseGif => f.write_str("ChooseGif"),
            Self::Gif(message) => f.debug_tuple("Gif").field(message).finish(),
            Self::CloseGif => f.write_str("CloseGif"),
            Self::GifFailed(slot) => f.debug_tuple("GifFailed").field(slot).finish(),
            Self::DismissGifFailed => f.write_str("DismissGifFailed"),
            Self::CropProgress { file_id, progress } => f
                .debug_struct("CropProgress")
                .field("file_id", file_id)
                .field(
                    "progress",
                    &match progress {
                        Progress::Done(Ok(bytes)) => format!("Done(<{} bytes>)", bytes.len()),
                        other => format!("{other:?}"),
                    },
                )
                .finish(),
            Self::DismissCropError => f.write_str("DismissCropError"),
            Self::DismissNotice => f.write_str("DismissNotice"),
            Self::ChangeUsername => f.write_str("ChangeUsername"),
            Self::Preview => f.write_str("Preview"),
            Self::NameStyle(message) => f.debug_tuple("NameStyle").field(message).finish(),
            Self::YourBanner(message) => f.debug_tuple("YourBanner").field(message).finish(),
            Self::WearTag(guild) => f.debug_tuple("WearTag").field(&guild.is_some()).finish(),
            Self::OpenLocalTime => f.write_str("OpenLocalTime"),
            Self::CloseLocalTime => f.write_str("CloseLocalTime"),
            Self::TimeZone(zone) => f
                .debug_tuple("TimeZone")
                .field(&zone.as_deref().map(len))
                .finish(),
            Self::LocalTimePrivacy(flag, on) => f
                .debug_tuple("LocalTimePrivacy")
                .field(flag)
                .field(on)
                .finish(),
            Self::BadgeShown(key, on) => f.debug_tuple("BadgeShown").field(key).field(on).finish(),
            Self::BadgeVariant(variant, on) => f
                .debug_tuple("BadgeVariant")
                .field(variant)
                .field(on)
                .finish(),
            Self::RetryBadges => f.write_str("RetryBadges"),
            Self::Scope(scope) => f.debug_tuple("Scope").field(scope).finish(),
            Self::RetryCommunity => f.write_str("RetryCommunity"),
            Self::Nick(text) => f.debug_tuple("Nick").field(&len(text)).finish(),
            Self::CommunityPronouns(text) => f
                .debug_tuple("CommunityPronouns")
                .field(&len(text))
                .finish(),
            Self::CommunityBio(text) => f.debug_tuple("CommunityBio").field(&len(text)).finish(),
            Self::CommunityAccent(color) => f.debug_tuple("CommunityAccent").field(color).finish(),
            Self::CommunityAccentReset => f.write_str("CommunityAccentReset"),
            Self::Mode(slot, mode) => f.debug_tuple("Mode").field(slot).field(mode).finish(),
        }
    }
}

/// What a [`Message`] asks of the shell.
pub enum Outcome {
    None,
    /// Tell the store.
    Action(UserAction),
    /// Show the open dialog for this picture, and answer with [`Message::Picked`].
    Pick(ImageSlot),
    /// Read the picked file, and answer with [`Message::Read`].
    Read(ReadRequest),
    /// Name the cropped avatar's PNG (`LocalFiles::keep_pasted`), and answer with
    /// [`Message::Cropped`].
    Keep(Arc<Vec<u8>>),
    /// Crop every frame of an animated pick on a thread (#1096), answering with
    /// [`Message::CropProgress`] for `file_id`.
    CropAnimated {
        file_id: u64,
        job: animated_crop::Job,
    },
    /// Name the cropped GIF `name` (`LocalFiles::keep_downloaded`), and answer with
    /// [`Message::Cropped`].
    KeepGif {
        gif: Arc<Vec<u8>>,
        name: String,
    },
    /// Tell the store these, in order.
    Actions(Vec<UserAction>),
    /// Download the GIF chosen in "Choose a GIF" (#1097), keep it as a file and answer with
    /// [`Message::Read`], or with [`Message::GifFailed`].
    Download(GifDownload),
}

/// A GIF chosen as the avatar or the banner, for the shell to download
/// (`downloadGifAsImageFile`): the files to try in order, the first that comes whole wins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifDownload {
    pub slot: ImageSlot,
    pub urls: Vec<url::Url>,
    /// `{id}.gif` (`sanitizeGifFileBaseName`).
    pub name: String,
    /// The largest file the account may send.
    pub max: u64,
}

impl fmt::Debug for Outcome {
    /// The cropped PNG as its length, never its bytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Action(action) => f.debug_tuple("Action").field(action).finish(),
            Self::Pick(slot) => f.debug_tuple("Pick").field(slot).finish(),
            Self::Read(request) => f.debug_tuple("Read").field(request).finish(),
            Self::Keep(png) => write!(f, "Keep(<{} bytes>)", png.len()),
            Self::CropAnimated { file_id, job } => f
                .debug_struct("CropAnimated")
                .field("file_id", file_id)
                .field("job", job)
                .finish(),
            Self::KeepGif { gif, name } => write!(f, "KeepGif(<{} bytes>, {name:?})", gif.len()),
            Self::Actions(actions) => f.debug_tuple("Actions").field(actions).finish(),
            Self::Download(request) => f.debug_tuple("Download").field(request).finish(),
        }
    }
}

fn edit(field: ProfileField) -> Outcome {
    Outcome::Action(UserAction::Profile(ProfileAction::Edit(field)))
}

fn community_edit(field: CommunityField) -> Outcome {
    Outcome::Action(UserAction::Profile(ProfileAction::Community(field)))
}

/// A picture picked (`Some`) or removed (`None`) for the form of `scope` (plan Decision 9):
/// the global form's `Avatar` / `Banner`; a community's picked file, or "Remove", which is
/// "Use global profile" there (`AvatarUploader.tsx:375-410`).
fn set_image(scope: ProfileScope, slot: ImageSlot, file: Option<FileRef>) -> Outcome {
    match scope {
        ProfileScope::Global => edit(match slot {
            ImageSlot::Avatar => ProfileField::Avatar(file),
            ImageSlot::Banner => ProfileField::Banner(file),
        }),
        ProfileScope::Community(_) => community_edit(match (slot, file) {
            (ImageSlot::Avatar, Some(file)) => CommunityField::Avatar(file),
            (ImageSlot::Banner, Some(file)) => CommunityField::Banner(file),
            (ImageSlot::Avatar, None) => CommunityField::AvatarMode(AssetMode::Inherit),
            (ImageSlot::Banner, None) => CommunityField::BannerMode(AssetMode::Inherit),
        }),
    }
}

/// Whether "Use custom image" of `slot` may be chosen in the community scope (spec §5.4); in
/// the global scope, always.
fn custom_allowed(app: &App, slot: ImageSlot) -> bool {
    let ProfileScope::Community(guild_id) = app.profile_edit.scope else {
        return true;
    };
    let rights = profile_edit::rights(app, guild_id);
    match slot {
        ImageSlot::Avatar => rights.custom_avatar(),
        ImageSlot::Banner => rights.custom_banner(),
    }
}

/// The community edit of the scope, when it is a community's.
fn scoped_community(app: &App) -> Option<&flaxative_core::profile_edit::community::CommunityEdit> {
    let ProfileScope::Community(guild_id) = app.profile_edit.scope else {
        return None;
    };
    app.profile_edit
        .community
        .as_ref()
        .filter(|edit| edit.guild_id == guild_id)
}

/// The refused-picture alert of the scope's form.
fn notice(app: &App) -> Option<ImageNotice> {
    match app.profile_edit.scope {
        ProfileScope::Global => app.profile_edit.notice,
        ProfileScope::Community(_) => scoped_community(app).and_then(|edit| edit.notice),
    }
}

/// The media type without parameters, in lower case.
fn media_type(file: &FileRef) -> String {
    file.content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// Whether `bytes` are a picture that must be sent as it is, never decoded into a still: a
/// GIF (the store takes every GIF as animated), an animated PNG (an `acTL` chunk before the
/// first `IDAT`) or an animated WebP (`VP8X` with its animation flag). Told by the bytes,
/// whatever the file's name says.
#[must_use]
pub fn keeps_its_bytes(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return true;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut at = 8;
        while let Some(header) = bytes.get(at..at + 8) {
            let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
            match &header[4..8] {
                b"acTL" => return true,
                b"IDAT" | b"IEND" => return false,
                _ => {}
            }
            let Some(next) = usize::try_from(length)
                .ok()
                .and_then(|length| at.checked_add(12)?.checked_add(length))
            else {
                return false;
            };
            at = next;
        }
        return false;
    }
    // RIFF <size> WEBP VP8X <size> <flags>: bit 1 of the flags is the animation.
    bytes.len() > 20
        && bytes.starts_with(b"RIFF")
        && &bytes[8..12] == b"WEBP"
        && &bytes[12..16] == b"VP8X"
        && bytes[20] & 0x02 != 0
}

/// Applies `message` and says what the shell has to do.
pub fn update(state: &mut State, message: Message, app: &App) -> Outcome {
    let limits = flaxative_core::profile_edit::limits(&app.session);
    let scope = app.profile_edit.scope;
    match message {
        Message::Nick(nick) => community_edit(CommunityField::Nick(nick)),
        Message::CommunityPronouns(text) => community_edit(CommunityField::Pronouns(text)),
        Message::CommunityBio(text) => community_edit(CommunityField::Bio(text)),
        Message::CommunityAccent(color) => community_edit(CommunityField::AccentColor(Some(color))),
        Message::CommunityAccentReset => community_edit(CommunityField::AccentColor(None)),
        // "Use custom image" changes nothing yet: the source picker (plan Decision 5).
        Message::Mode(slot, AssetMode::Custom) => update(state, Message::Change(slot), app),
        Message::Mode(_, _) if scope == ProfileScope::Global => Outcome::None,
        Message::Mode(ImageSlot::Avatar, mode) => community_edit(CommunityField::AvatarMode(mode)),
        Message::Mode(ImageSlot::Banner, mode) => community_edit(CommunityField::BannerMode(mode)),
        Message::Change(slot) if !custom_allowed(app, slot) => Outcome::None,
        Message::GlobalName(name) => edit(ProfileField::GlobalName(name)),
        Message::Pronouns(pronouns) => edit(ProfileField::Pronouns(pronouns)),
        Message::Bio(bio) => edit(ProfileField::Bio(bio)),
        Message::AccentColor(color) => edit(ProfileField::AccentColor(Some(color))),
        Message::AccentReset => edit(ProfileField::AccentColor(None)),
        Message::Change(ImageSlot::Banner) if !limits.banner => Outcome::None,
        // `openAssetSourceModal`: upload a file, or choose a GIF.
        Message::Change(slot) => {
            state.source = Some(slot);
            Outcome::None
        }
        // `handlePickUpload`: the dialog opens and the source picker closes.
        Message::UploadFile => state.source.take().map_or(Outcome::None, Outcome::Pick),
        Message::CloseSource => {
            state.source = None;
            Outcome::None
        }
        // The source picker gives way to the GIF picker, on its default view.
        Message::ChooseGif => match state.source {
            Some(slot) if gif_allowed(app) => {
                state.source = None;
                state.gif = Some((slot, gifs::State::default()));
                Outcome::Action(UserAction::OpenGifView(
                    flaxative_core::chat::GifView::Default,
                ))
            }
            _ => Outcome::None,
        },
        Message::Gif(message) => gif_message(state, app, message, limits.avatar_max),
        Message::CloseGif => {
            state.gif = None;
            Outcome::None
        }
        Message::GifFailed(slot) => {
            state.gif_failed = Some(slot);
            Outcome::None
        }
        Message::DismissGifFailed => {
            state.gif_failed = None;
            Outcome::None
        }
        Message::Remove(slot) => set_image(scope, slot, None),
        Message::Picked(_, None) => Outcome::None,
        Message::Picked(slot, Some(file)) => {
            // A file the store will refuse (too large, not an image), an SVG (nothing here
            // draws it) and a file not on disk go as picked; the rest is read first.
            let readable = file.size <= limits.avatar_max
                && matches!(file.source, FileSource::Path(_))
                && media_type(&file).starts_with("image/")
                && media_type(&file) != "image/svg+xml";
            match &file.source {
                FileSource::Path(path) if readable => Outcome::Read(ReadRequest {
                    slot,
                    path: path.clone(),
                    max: usize::try_from(limits.avatar_max).unwrap_or(usize::MAX),
                    file,
                }),
                _ => set_image(scope, slot, Some(file)),
            }
        }
        Message::Read { slot, file, bytes } => read(state, slot, file, bytes, &limits, scope),
        Message::Crop(message) => crop(state, message, limits.avatar_max, scope),
        Message::Cropped(file) => match state.cropped.take() {
            Some((slot, picture)) => {
                state.previews.insert(file.id, picture);
                set_image(scope, slot, Some(file))
            }
            None => Outcome::None,
        },
        Message::CropProgress { file_id, progress } => cropping(state, file_id, progress),
        Message::DismissCropError => {
            state.crop_error = None;
            Outcome::None
        }
        Message::DismissNotice => {
            Outcome::Action(UserAction::Profile(ProfileAction::DismissNotice))
        }
        Message::ChangeUsername => Outcome::Action(UserAction::Profile(ProfileAction::Username(
            UsernameAction::Open,
        ))),
        Message::Preview => Outcome::None,
        Message::OpenLocalTime => {
            state.local_time = true;
            Outcome::None
        }
        Message::CloseLocalTime => {
            state.local_time = false;
            Outcome::None
        }
        // The modal edits the form, as the original's (`form.setValue`): saved with the bar.
        Message::TimeZone(zone) => edit(ProfileField::Timezone(zone)),
        Message::LocalTimePrivacy(flag, on) => edit(ProfileField::TimezonePrivacy { flag, on }),
        Message::BadgeShown(key, shown) => edit(ProfileField::BadgeHidden {
            key,
            hidden: !shown,
        }),
        Message::BadgeVariant(variant, on) => edit(ProfileField::BadgeVariant { variant, on }),
        Message::RetryBadges => Outcome::Action(UserAction::Profile(ProfileAction::RetryBadges)),
        // The store refuses it while a form is dirty or saving (the bar flashes).
        Message::Scope(scope) => {
            Outcome::Action(UserAction::Profile(ProfileAction::SelectScope(scope)))
        }
        Message::RetryCommunity => {
            Outcome::Action(UserAction::Profile(ProfileAction::RetryCommunity))
        }
        // Saved at once, as a whole; nothing while not live (the rows are off then).
        Message::WearTag(guild) => match flaxative_core::guild_tags::wear_model(app) {
            Some(model) if model.live && model.pending.is_none() && model.worn != guild => {
                Outcome::Action(UserAction::GuildTags(
                    flaxative_core::guild_tags::GuildTagAction::Wear(guild),
                ))
            }
            _ => Outcome::None,
        },
        Message::NameStyle(message) => {
            cosmetics_picker::update(&mut state.name_style, message, app, None)
                .into_iter()
                .next()
                .map_or(Outcome::None, Outcome::Action)
        }
        Message::YourBanner(message) => personal_banner::update(
            &mut state.your_banner,
            &mut state.name_style,
            message,
            app,
            None,
        )
        .into_iter()
        .next()
        .map_or(Outcome::None, Outcome::Action),
    }
}

/// Whether the source picker offers the GIF provider: the instance has GIFs (the original
/// always passes `onSelectGif` for the avatar and the banner; an animated avatar without the
/// grant is refused once chosen, as one picked from disk is).
#[must_use]
pub fn gif_allowed(app: &App) -> bool {
    app.session.gif.is_some()
}

/// The source picker's hint (`formatImageUploadRecommendedHint` for the avatar, with the
/// animated formats where they are granted; `formatImageUploadMinimumHint` for the banner).
#[must_use]
pub fn upload_hint(
    slot: ImageSlot,
    limits: &flaxative_core::profile_edit::ProfileLimits,
) -> String {
    let max = crate::widgets::message_content::file_card::format_size(limits.avatar_max);
    match slot {
        ImageSlot::Avatar => {
            let formats = if limits.animated_avatar {
                overview::ANIMATED_FORMATS
            } else {
                overview::STATIC_FORMATS
            };
            format!("{formats}. Max {max}. Recommended: {AVATAR_RECOMMENDED_SIZE}")
        }
        ImageSlot::Banner => format!(
            "{}. Max {max}. Minimum: {BANNER_MINIMUM_SIZE} ({BANNER_ASPECT_RATIO})",
            overview::ANIMATED_FORMATS
        ),
    }
}

/// A message of "Choose a GIF"'s picker: the store hears its searches and views; a pick
/// closes it and asks the shell for the GIF's file, within the account's limit.
fn gif_message(state: &mut State, app: &App, message: gifs::Message, max: u64) -> Outcome {
    let Some((slot, picker)) = state.gif.as_mut() else {
        return Outcome::None;
    };
    let slot = *slot;
    match gifs::update(picker, message, app) {
        gifs::Outcome::Store(actions) => Outcome::Actions(actions),
        // Saved media are not GIFs of the provider.
        gifs::Outcome::SavedMedia => Outcome::None,
        gifs::Outcome::Pick(pick_id) => {
            state.gif = None;
            match overview::chosen_gif(app, &pick_id) {
                Some((urls, name)) if !urls.is_empty() => Outcome::Download(GifDownload {
                    slot,
                    urls,
                    name,
                    max,
                }),
                _ => {
                    state.gif_failed = Some(slot);
                    Outcome::None
                }
            }
        }
    }
}

/// A picked file was read: a picture opens the crop step, the avatar's round one or the
/// banner's 17:6 one (#1096), an animated one too where the account may send it (the
/// original's animated avatar without the grant is refused before the crop: here the store
/// refuses it, with its alert); anything else goes into the draft as picked, its picture
/// kept for the preview.
fn read(
    state: &mut State,
    slot: ImageSlot,
    file: FileRef,
    bytes: Option<Arc<Vec<u8>>>,
    limits: &flaxative_core::profile_edit::ProfileLimits,
    scope: ProfileScope,
) -> Outcome {
    let animated = matches!(media_type(&file).as_str(), "image/gif" | "image/apng")
        || bytes.as_ref().is_some_and(|bytes| keeps_its_bytes(bytes));
    let may_crop = match slot {
        ImageSlot::Avatar => !animated || limits.animated_avatar,
        ImageSlot::Banner => limits.banner,
    };
    // Decoded here (its first frame for an animated one), so the preview draws from the
    // first frame it is shown in.
    let decoded = bytes
        .as_ref()
        .and_then(|bytes| ::image::load_from_memory(bytes).ok())
        .map(|picture| picture.to_rgba8());
    match decoded {
        Some(picture) if may_crop => {
            let shape = match slot {
                ImageSlot::Avatar => CropShape::ICON,
                ImageSlot::Banner => CropShape::PROFILE_BANNER,
            };
            state.crop = Some(AvatarCrop {
                picture: rgba_handle(&picture),
                crop: Crop::shaped(file.id, picture, shape),
                slot,
                animated: if animated { bytes } else { None },
                busy: None,
                file,
            });
            return Outcome::None;
        }
        Some(picture) => {
            state.previews.insert(file.id, rgba_handle(&picture));
        }
        None => {}
    }
    set_image(scope, slot, Some(file))
}

fn rgba_handle(picture: &::image::RgbaImage) -> Handle {
    Handle::from_rgba(picture.width(), picture.height(), picture.as_raw().clone())
}

fn crop(
    state: &mut State,
    message: group_settings::Message,
    max_bytes: u64,
    scope: ProfileScope,
) -> Outcome {
    use group_settings::Message as Step;
    let busy = state.crop.as_ref().is_some_and(|open| open.busy.is_some());
    match message {
        Step::CropCancel => {
            state.crop = None;
            Outcome::None
        }
        // While the animated crop runs, only "Cancel" does anything.
        _ if busy => Outcome::None,
        Step::CropSkip => match state.crop.take() {
            Some(open) => skip(state, open, scope),
            None => Outcome::None,
        },
        Step::CropSave => {
            let Some(open) = state.crop.take() else {
                return Outcome::None;
            };
            // Untouched and skippable: the file goes as picked (`handleSave`).
            if !open.crop.has_edits() && open.crop.skip {
                return skip(state, open, scope);
            }
            if let Some(bytes) = &open.animated {
                let job = open.crop.animated_job(Arc::clone(bytes), max_bytes);
                let file_id = open.file.id;
                state.crop = Some(AvatarCrop {
                    busy: Some(Progress::Preparing),
                    ..open
                });
                return Outcome::CropAnimated { file_id, job };
            }
            match open.crop.export() {
                Some((png, picture)) => {
                    state.cropped = Some((
                        open.slot,
                        Handle::from_rgba(picture.width(), picture.height(), picture.into_raw()),
                    ));
                    Outcome::Keep(Arc::new(png))
                }
                None => Outcome::None,
            }
        }
        other => {
            if let Some(open) = state.crop.as_mut() {
                group_settings::crop_step(&mut open.crop, &other);
            }
            Outcome::None
        }
    }
}

/// "Skip cropping": the file goes as picked, its picture as the preview.
fn skip(state: &mut State, open: AvatarCrop, scope: ProfileScope) -> Outcome {
    state.previews.insert(open.file.id, open.picture);
    set_image(scope, open.slot, Some(open.file))
}

/// The animated crop of the pick `file_id` moved on: its progress on the save button, the
/// GIF to be named once done (its first frame cut as the preview), or "Couldn't crop image".
/// A crop that was cancelled, or is for another pick, is let go.
fn cropping(state: &mut State, file_id: u64, progress: Progress) -> Outcome {
    let Some(open) = state.crop.as_mut().filter(|open| open.file.id == file_id) else {
        return Outcome::None;
    };
    if open.busy.is_none() {
        return Outcome::None;
    }
    let Progress::Done(result) = progress else {
        open.busy = Some(progress);
        return Outcome::None;
    };
    let Some(open) = state.crop.take() else {
        return Outcome::None;
    };
    match result {
        Ok(gif) => {
            let preview = open.crop.export().map_or_else(
                || open.picture.clone(),
                |(_, picture)| {
                    Handle::from_rgba(picture.width(), picture.height(), picture.into_raw())
                },
            );
            state.cropped = Some((open.slot, preview));
            Outcome::KeepGif {
                gif,
                name: gif_name(&open.file.name),
            }
        }
        Err(error) => {
            let fallback = match open.slot {
                ImageSlot::Avatar => CROP_AVATAR_FAILED,
                ImageSlot::Banner => CROP_BANNER_FAILED,
            };
            state.crop_error = Some(error.message(fallback));
            Outcome::None
        }
    }
}

/// The cropped GIF's name: the pick's, its extension `.gif`.
#[must_use]
pub fn gif_name(picked: &str) -> String {
    let stem = match picked.rfind('.') {
        Some(dot) if dot > 0 => &picked[..dot],
        _ => picked,
    };
    let stem = if stem.is_empty() { "image" } else { stem };
    format!("{stem}.gif")
}

fn on_tab(app: &App) -> bool {
    app.ui.settings == Some(SettingsTab::MyProfile)
}

/// Follows the store: while the tab shows, asks for the own profile once per opening (the
/// store's cache answers when it has it) and, on a server with member cosmetics, what the
/// "Name style" card lists (`OpenCosmeticsPicker`, for the first community of the rail: the
/// store asks for every community's list whichever it names); leaving the tab closes the
/// crop step and forgets the card's draft; the pictures go with the form. The card's draft
/// is also forgotten, and its lists asked for again, when the window shows another account.
pub fn sync(state: &mut State, app: &App) -> Vec<UserAction> {
    // The pictures go once no form can hold a picked file (plan Decision 10): a dirty
    // community draft waiting with its scope keeps its own.
    let community_form = app
        .profile_edit
        .community
        .as_ref()
        .is_some_and(|edit| edit.form.is_some());
    if app.profile_edit.form.is_none() && !community_form {
        state.previews.clear();
        state.cropped = None;
    }
    if !on_tab(app) {
        state.fetched = false;
        state.crop = None;
        state.crop_error = None;
        state.source = None;
        state.gif = None;
        state.gif_failed = None;
        state.local_time = false;
        state.name_style = cosmetics_picker::State::default();
        state.name_style_fetched = false;
        state.your_banner = personal_banner::State::default();
        return Vec::new();
    }
    let Some(me) = app.session.user() else {
        return Vec::new();
    };
    let owner = Some((app.session.instance.clone(), me.id));
    if state.name_style_owner != owner {
        state.name_style = cosmetics_picker::State::default();
        state.name_style_fetched = false;
        state.your_banner = personal_banner::State::default();
        state.name_style_owner = owner;
    }
    let mut actions = Vec::new();
    if !state.fetched {
        state.fetched = true;
        actions.push(UserAction::FetchProfile {
            user_id: me.id,
            guild_id: None,
        });
    }
    if !state.name_style_fetched && cosmetics_picker::available(app) {
        state.name_style_fetched = true;
        if let Some(guild) = flaxative_core::selectors::sidebar::guild_order(app).first() {
            actions.push(UserAction::OpenCosmeticsPicker(*guild));
        }
    }
    if cosmetics_picker::available(app) {
        actions.extend(personal_banner::sync(
            &mut state.your_banner,
            &mut state.name_style,
            app,
            None,
        ));
    }
    actions
}

/// Whether Escape is the page's: the crop step, the refused-image alert or a confirm of the
/// "Your banner" card is open.
#[must_use]
pub fn takes_escape(state: &State, app: &App) -> bool {
    on_tab(app)
        && (state.crop.is_some()
            || state.crop_error.is_some()
            || state.source.is_some()
            || state.gif.is_some()
            || state.gif_failed.is_some()
            || state.local_time
            || notice(app).is_some()
            || state.your_banner.confirm().is_some())
}

/// What Escape closes first: the crop step, then the "Your banner" card's confirm (as in the
/// sheet; a form whose upload is on its way stays), then the refused-image alert.
pub fn escape(state: &mut State, app: &App) -> Option<Vec<UserAction>> {
    if !on_tab(app) {
        return None;
    }
    if state.crop_error.take().is_some()
        || state.gif_failed.take().is_some()
        || state.gif.take().is_some()
        || state.source.take().is_some()
        || state.crop.take().is_some()
        || std::mem::take(&mut state.local_time)
    {
        return Some(Vec::new());
    }
    if state.your_banner.escape() {
        return Some(Vec::new());
    }
    notice(app)
        .is_some()
        .then(|| vec![UserAction::Profile(ProfileAction::DismissNotice)])
}

/// The pictures of the draft's picked avatar and banner, for the preview card: the global
/// form's, or in a community scope the community form's (plan Decision 10).
#[must_use]
pub fn pictures(state: &State, app: &App) -> Pictures {
    let picked = |value: &ImageValue| match value {
        ImageValue::Picked(file) => state.previews.get(&file.id).cloned(),
        ImageValue::Server(_) => None,
    };
    if app.profile_edit.scope != ProfileScope::Global {
        let chosen = |choice: &AssetChoice| match choice {
            AssetChoice::Custom(value) => picked(value),
            AssetChoice::Inherit | AssetChoice::Unset => None,
        };
        return scoped_community(app)
            .and_then(|edit| edit.form.as_ref())
            .map_or_else(Pictures::default, |form| Pictures {
                avatar: chosen(&form.draft.avatar),
                banner: chosen(&form.draft.banner),
            });
    }
    app.profile_edit
        .form
        .as_ref()
        .map_or_else(Pictures::default, |form| Pictures {
            avatar: picked(&form.draft.avatar),
            banner: picked(&form.draft.banner),
        })
}

/// The display name's placeholder: the username (`placeholder={user.username}`).
#[must_use]
pub fn display_name_placeholder(page: &ProfilePage) -> &str {
    &page.global_name_placeholder
}

/// Whether a layer is over the tab: its crop step, "Local time", the refused-image alert,
/// the username modal or the camera test (Settings draws them over the page), so the
/// page's keyboard buttons ("Your banner"'s, #1567) take no key.
#[must_use]
pub fn covered(app: &App, state: &State) -> bool {
    state.crop.is_some()
        || state.local_time
        || notice(app).is_some()
        || flaxative_core::selectors::profile_edit::username(app).is_some()
        || crate::screens::main::camera_preview::model(app, false).is_some()
}

/// `screen` with the crop step or the refused-image alert over it, while the tab shows.
pub fn over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    app: &App,
    state: &State,
    map: fn(Message) -> M,
) -> Element<'a, M> {
    if !on_tab(app) {
        return screen;
    }
    if let Some(slot) = state.source {
        let limits = flaxative_core::profile_edit::limits(&app.session);
        let title = match slot {
            ImageSlot::Avatar => CHANGE_AVATAR,
            ImageSlot::Banner => CHANGE_BANNER,
        };
        let gif = gif_allowed(app).then(|| overview::gif_card(app, map(Message::ChooseGif)));
        let card = crate::widgets::asset_source::view(
            title,
            upload_hint(slot, &limits),
            map(Message::UploadFile),
            gif,
            map(Message::CloseSource),
        );
        return modal::over(screen, card, map(Message::CloseSource));
    }
    if let Some(slot) = state.gif_failed {
        let title = match slot {
            ImageSlot::Avatar => flaxative_core::profile_edit::images::COULDNT_UPLOAD_AVATAR,
            ImageSlot::Banner => flaxative_core::profile_edit::images::COULDNT_UPLOAD_BANNER,
        };
        let card = modal::card(
            title,
            Some(map(Message::DismissGifFailed)),
            modal::description(overview::INVALID_IMAGE.to_owned()),
            vec![
                buttons::primary(CLOSE)
                    .on_press(map(Message::DismissGifFailed))
                    .into(),
            ],
            modal::SMALL,
        );
        return modal::over(screen, card, map(Message::DismissGifFailed));
    }
    if let Some(error) = &state.crop_error {
        let card = modal::card(
            animated_crop::CROP_FAILED_TITLE,
            Some(map(Message::DismissCropError)),
            modal::description(error.clone()),
            vec![
                buttons::primary(CLOSE)
                    .on_press(map(Message::DismissCropError))
                    .into(),
            ],
            modal::SMALL,
        );
        return modal::over(screen, card, map(Message::DismissCropError));
    }
    if let Some(open) = &state.crop {
        let (title, description, save) = match open.slot {
            ImageSlot::Avatar => (CROP_TITLE, CROP_DESCRIPTION, SAVE_AVATAR),
            ImageSlot::Banner => (CROP_BANNER_TITLE, CROP_BANNER_DESCRIPTION, SAVE_BANNER),
        };
        let busy = open.busy.as_ref().map(animated_crop::progress_label);
        let card =
            group_settings::crop_view_busy(&open.crop, title, description, save, busy.as_deref())
                .map(move |message| map(Message::Crop(message)));
        return modal::over(
            screen,
            card,
            map(Message::Crop(group_settings::Message::CropCancel)),
        );
    }
    if state.local_time {
        let page = profile_edit::page(app);
        let card = local_time_modal(&page).map(map);
        return modal::over(screen, card, map(Message::CloseLocalTime));
    }
    if let Some(notice) = notice(app) {
        let card = modal::card(
            notice.title(),
            Some(map(Message::DismissNotice)),
            modal::description(notice.message()),
            vec![
                buttons::primary(CLOSE)
                    .on_press(map(Message::DismissNotice))
                    .into(),
            ],
            modal::SMALL,
        );
        return modal::over(screen, card, map(Message::DismissNotice));
    }
    screen
}

/// `screen` with "Choose a GIF" over it while it is open on this tab (#1097): drawn apart
/// from [`over`] because its grid borrows the store and the images for the view's life.
pub fn gif_over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    map: fn(Message) -> M,
) -> Element<'a, M> {
    match &state.gif {
        Some((_, picker)) if on_tab(app) => {
            let card =
                overview::gif_picker_modal(app, picker, media, Message::Gif, Message::CloseGif)
                    .map(map);
            modal::over(screen, card, map(Message::CloseGif))
        }
        _ => screen,
    }
}

/// The previews of "Choose a GIF"'s tiles in view, which load; and those that play.
#[must_use]
pub fn gif_wanted(app: &App, state: &State) -> (Vec<url::Url>, Vec<url::Url>) {
    match &state.gif {
        Some((_, picker)) if on_tab(app) => overview::gif_picker_wanted(app, picker),
        _ => (Vec::new(), Vec::new()),
    }
}

/// What the `profile-customization` panel draws, as the store has it: the global page, the
/// "Profile type" selector and, in a community scope, the community page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfilePanel {
    pub page: ProfilePage,
    pub scope: ScopeRow,
    /// `None` in the global scope.
    pub community: Option<CommunityPage>,
}

/// The panel of the store `app`.
#[must_use]
pub fn panel(app: &App) -> ProfilePanel {
    ProfilePanel {
        page: profile_edit::page(app),
        scope: profile_edit::scope_row(app),
        community: profile_edit::community(app),
    }
}

/// Whether the section `section` of `tab` is not drawn: the "Badges" panel is the global
/// profile's, and is left out in a community scope (spec §5.10).
#[must_use]
pub fn hidden(app: &App, tab: SettingsTab, section: &str) -> bool {
    tab == SettingsTab::MyProfile
        && section == "profile-badges"
        && app.profile_edit.scope != ProfileScope::Global
}

/// The page with its preview, laid out for the panel's width (side by side from
/// [`WIDE_FROM`]), and, in the global scope on a server with member cosmetics, the "Name
/// style" card under it (its fonts drawn once `fonts` has them).
pub fn view<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    fonts: Option<&'a LoadedFonts>,
) -> Element<'a, Message> {
    let page: Element<'a, Message> = responsive(move |size| {
        layout(
            &panel(app),
            Some(preview(app, state, media)),
            size.width,
            Some(media),
        )
    })
    .height(Shrink)
    .into();
    // "Community tag" and "Name style" are for every community at once (spec §5.10).
    if app.profile_edit.scope != ProfileScope::Global {
        return page;
    }
    let page = match community_tag(app, media) {
        Some(section) => column![page, section].spacing(ROWS_GAP).into(),
        None => page,
    };
    match name_style(app, state, media, fonts) {
        Some(card) => column![page, card].spacing(ROWS_GAP).into(),
        None => page,
    }
}

/// "Community tag" (#1530): the section's title and its line.
pub const COMMUNITY_TAG: &str = "Community tag";
pub const COMMUNITY_TAG_DESCRIPTION: &str =
    "Wear the tag of one of your communities after your name, everywhere.";
/// The row that wears none.
pub const NO_TAG: &str = "None";
/// Shown when no community of the user's has a tag.
pub const NO_TAGGED_COMMUNITIES: &str = "None of your communities has a tag yet.";
/// Under the rows while the connection is not live.
pub const TAG_NOT_LIVE: &str = "You can change this once you're connected again.";
/// The height of a "Community tag" row.
const TAG_ROW_HEIGHT: f32 = 40.0;
const TAG_ICON: f32 = 24.0;

/// The "Community tag" section: "None", then each community of the user's that has a tag (its
/// icon, name and chip), the one worn checked; a click wears it at once. `None` on a server
/// without community tags.
pub fn community_tag<'a>(app: &App, media: &media::State) -> Option<Element<'a, Message>> {
    use crate::theme::tokens::DARK;
    use crate::widgets::tag_chip::{self, ChipSize};
    let model = flaxative_core::guild_tags::wear_model(app)?;
    let images = crate::screens::main::status_popout::images(
        media,
        crate::screens::main::status_popout::endpoints(app),
    );
    let enabled = model.live && model.pending.is_none();
    let chosen = model.pending.unwrap_or(model.worn);
    let row_of = |guild: Option<fluxer_proto::Snowflake>,
                  content: Element<'a, Message>|
     -> Element<'a, Message> {
        let selected = chosen == guild;
        let radio = iced::widget::radio("", 0u8, selected.then_some(0u8), move |_| {
            Message::WearTag(guild)
        })
        .size(16);
        let line = iced::widget::row![radio, content]
            .spacing(DARK.spacing.s3)
            .align_y(iced::Center)
            .height(TAG_ROW_HEIGHT);
        let mut button = iced::widget::button(line)
            .padding([0, 8])
            .width(Fill)
            .style(move |theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(
                    status,
                    iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed
                );
                iced::widget::button::Style {
                    background: (selected || hovered).then(|| {
                        if selected {
                            colors.background_modifier_selected.into()
                        } else {
                            colors.background_modifier_hover.into()
                        }
                    }),
                    text_color: colors.text_primary,
                    border: iced::border::rounded(DARK.radii.md),
                    ..iced::widget::button::Style::default()
                }
            });
        if enabled {
            button = button.on_press(Message::WearTag(guild));
        }
        button.into()
    };
    let mut rows = iced::widget::Column::new().spacing(2).push(row_of(
        None,
        text(NO_TAG)
            .size(form::BODY_SIZE)
            .line_height(iced::Pixels(form::BODY_LINE_HEIGHT))
            .into(),
    ));
    for option in &model.options {
        let picture = option
            .icon
            .as_ref()
            .and_then(|icon| media.images.get(&icon.still))
            .cloned();
        let icon: Element<'a, Message> = match picture {
            Some(handle) => container(iced::widget::image(handle).width(TAG_ICON).height(TAG_ICON))
                .width(TAG_ICON)
                .height(TAG_ICON)
                .clip(true)
                .style(|_: &Theme| container::Style {
                    border: iced::border::rounded(TAG_ICON / 2.0),
                    ..container::Style::default()
                })
                .into(),
            None => container(
                text(crate::screens::main::acronym(&option.name))
                    .size(10.0)
                    .style(crate::theme::palette::text::default),
            )
            .center(TAG_ICON)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_accent.into()),
                border: iced::border::rounded(TAG_ICON / 2.0),
                ..container::Style::default()
            })
            .into(),
        };
        let art = tag_chip::art(&option.chip, ChipSize::Cozy, images.as_ref());
        let content = iced::widget::row![
            icon,
            text(option.name.clone())
                .size(form::BODY_SIZE)
                .line_height(iced::Pixels(form::BODY_LINE_HEIGHT))
                .wrapping(iced::widget::text::Wrapping::None),
            tag_chip::view(
                &art,
                ChipSize::Cozy,
                |theme: &Theme| theme.colors().background_secondary_lighter,
                None::<fn(fluxer_proto::Snowflake, iced::Rectangle) -> Message>,
            ),
        ]
        .spacing(DARK.spacing.s3)
        .align_y(iced::Center);
        rows = rows.push(row_of(Some(option.guild_id), content.into()));
    }
    let mut content = iced::widget::Column::new()
        .spacing(DARK.spacing.s2)
        .push(rows);
    if model.options.is_empty() {
        content = content.push(form::body_text(NO_TAGGED_COMMUNITIES));
    }
    if !model.live {
        content = content.push(form::body_text(TAG_NOT_LIVE));
    }
    if let Some(error) = model.error {
        content =
            content.push(
                text(error)
                    .size(form::BODY_SIZE)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().status_danger),
                    }),
            );
    }
    Some(form::section(
        COMMUNITY_TAG,
        Some(COMMUNITY_TAG_DESCRIPTION),
        Some(content.into()),
    ))
}

/// `.card`: the settings' bordered card.
const CARD_PADDING: f32 = 16.0;
const CARD_RADIUS: f32 = 8.0;

/// The "Name style" card: the picker for every community, and "Use in all my communities".
/// `None` without member cosmetics.
pub fn name_style<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    fonts: Option<&'a LoadedFonts>,
) -> Option<Element<'a, Message>> {
    if !cosmetics_picker::available(app) {
        return None;
    }
    let cx = cosmetics_picker::Context {
        app,
        guild: None,
        state: &state.name_style,
        media,
        fonts,
    };
    let your_banner = personal_card(app, None).map(|card| {
        personal_banner::view(
            app,
            &card,
            &state.your_banner,
            &state.name_style,
            media,
            None,
            !covered(app, state),
        )
        .map(Message::YourBanner)
    });
    let body = cosmetics_picker::body_with_card(cx, your_banner, Message::NameStyle);
    // The last result beside the button (UI review finding 10).
    let footer: Element<'a, cosmetics_picker::Message> = iced::widget::row![
        container(cosmetics_picker::status_line(app, &state.name_style)).width(Fill),
        cosmetics_picker::action(
            app,
            USE_IN_ALL_MY_COMMUNITIES,
            true,
            cosmetics_picker::can_use_everywhere(&state.name_style, app, None),
            cosmetics_picker::Message::Everywhere,
        ),
    ]
    .align_y(iced::Center)
    .into();
    let content = column![body, footer.map(Message::NameStyle)].spacing(ROWS_GAP);
    let card = container(content)
        .padding(CARD_PADDING)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            border: iced::border::rounded(CARD_RADIUS)
                .width(1.0)
                .color(theme.colors().background_header_secondary),
            ..container::Style::default()
        });
    Some(form::section(NAME_STYLE, None, Some(card.into())))
}

/// The page without its preview: what a view that does not hold the store for its whole
/// life can draw (the card renders the bio with the store's emoji and mentions). The
/// selector's communities show their acronyms.
pub fn view_form<'a>(panel: &ProfilePanel) -> Element<'a, Message> {
    layout(panel, None, 0.0, None)
}

/// `.container { margin-bottom: 1rem }` (`ProfileTypeSelector.module.css:3-5`): the selector
/// above the section.
const SELECTOR_GAP: f32 = 16.0;
/// `.loadingContainer { padding: 3rem 0 }` (`MyProfileTab.module.css:3-9`).
const LOADING_PADDING: f32 = 48.0;
/// The id of the community page's spinner.
pub const COMMUNITY_LOADING_ID: &str = "settings-profile-community-loading";

/// "Profile type" (`ProfileTypeSelector.tsx`): the label, the searchable select of "Global
/// profile" and the user's communities (their icons once `media` has them, else their
/// acronyms, 28 px round), at half opacity and shut while `row.disabled`; in a community
/// scope, the line under it (14 px, muted, 8 px above).
fn scope_selector<'a>(row: &ScopeRow, media: Option<&media::State>) -> Element<'a, Message> {
    let mut choices = vec![form::Choice::new(
        ProfileScope::Global,
        profile_edit::GLOBAL_PROFILE,
    )];
    choices.extend(row.communities.iter().map(|community| {
        let image = community
            .icon
            .as_ref()
            .and_then(|icon| media?.images.get(&icon.still))
            .cloned();
        let picture = match image {
            Some(handle) => form::ChoicePicture::Image(handle),
            None => form::ChoicePicture::Acronym(crate::screens::main::acronym(&community.name)),
        };
        form::Choice::new(
            ProfileScope::Community(community.guild_id),
            community.name.clone(),
        )
        .picture(Some(picture))
    }));
    // `.label.disabled`: the label greys with the field.
    let alpha = if row.disabled { 0.5 } else { 1.0 };
    let title = text(PROFILE_TYPE)
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .style(move |theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary.scale_alpha(alpha)),
        });
    let select = form::select(&choices, Some(&row.selected), Message::Scope).disabled(row.disabled);
    let line = matches!(row.selected, ProfileScope::Community(_))
        .then(|| note(profile_edit::EDITING_COMMUNITY_PROFILE));
    column![title, select]
        .push(line)
        .spacing(LABEL_GAP)
        .width(Fill)
        .into()
}

/// A community scope's section body (spec §5.2): the spinner alone while its profile loads,
/// "Your community profile couldn't be loaded." with "Try again", or the community form
/// beside `preview`.
fn community_body<'a>(
    page: &CommunityPage,
    preview: Option<Element<'a, Message>>,
    width: f32,
) -> Element<'a, Message> {
    use flaxative_core::selectors::profile_edit::{COMMUNITY_LOAD_FAILED, TRY_AGAIN};
    match page {
        CommunityPage::Loading => {
            container(crate::screens::entity_settings::invite_list::spinner())
                .id(iced::widget::Id::new(COMMUNITY_LOADING_ID))
                .center_x(Fill)
                .padding([LOADING_PADDING, 0.0])
                .into()
        }
        CommunityPage::Failed => row![
            note(COMMUNITY_LOAD_FAILED),
            small(TRY_AGAIN, false, Some(Message::RetryCommunity)),
        ]
        .spacing(BADGE_ITEM_GAP)
        .align_y(Center)
        .into(),
        CommunityPage::Ready(form) => beside(community_rows(form), preview, width),
    }
}

/// The community form's rows (spec §3.2, §5.3–§5.5; `MyProfileTab.tsx:840-974`): "Community
/// nickname" where "Display name" is on the global page, "Pronouns", without per-community
/// profiles the instance's notice, the avatar's and the banner's three choices, "Accent
/// color" and "About me". Every control is disabled while the account may not edit its
/// profile (spec §5.11); without per-community profiles the banner's "Use custom image", the
/// colour and the bio are (spec §5.5).
fn community_rows<'a>(form: &CommunityForm) -> Element<'a, Message> {
    let open = form.locked.is_none();
    let per_guild = form.rights.per_guild;
    let nick = column![
        field(
            COMMUNITY_NICKNAME,
            synced(&form.nick_placeholder, &form.nick)
                .on_input_maybe((open && form.can_change_nick).then_some(Message::Nick)),
            form.errors.nick.clone(),
        ),
        note(if form.can_change_nick {
            NICKNAME_FOOTER
        } else {
            NICKNAME_NOT_ALLOWED
        }),
    ]
    .spacing(LABEL_GAP);
    let pronouns = field(
        PRONOUNS,
        synced("", &form.pronouns).on_input_maybe(open.then_some(Message::CommunityPronouns)),
        form.errors.pronouns.clone(),
    );
    let notice = (!per_guild).then(|| {
        crate::screens::settings::system_shortcuts::warning_alert(None, NOT_ENABLED_NOTICE, None)
    });
    let accent = Column::new()
        .push(
            color_field::view(
                form.accent_color.unwrap_or(DEFAULT_ACCENT_COLOR),
                Message::CommunityAccent,
            )
            .label(ACCENT_COLOR)
            .description(ACCENT_COLOR_DESCRIPTION)
            .reset_to(DEFAULT_ACCENT_COLOR, Message::CommunityAccentReset)
            .disabled(!open || !per_guild),
        )
        .push(form.errors.accent_color.clone().map(error_text))
        .spacing(LABEL_GAP);
    column![nick, pronouns]
        .push(notice)
        .push(mode_row(ImageSlot::Avatar, form))
        .push(mode_row(ImageSlot::Banner, form))
        .push(accent)
        .push(community_bio_row(form))
        .spacing(ROWS_GAP)
        .width(Fill)
        .into()
}

/// A community picture (spec §3.3, §5.4; `AvatarUploader.tsx:337-410`,
/// `BannerUploader.tsx:133-152, 303-330`): its label, the three choices with their
/// descriptions, the server's checked; in "Use custom image", "Change …" and, with a
/// picture, "Remove …" under them. "Use custom image" opens the source picker
/// ([`Message::Change`]) and is greyed where the account may not have one (still checked if
/// it is the choice); "Remove" is "Use global profile", which an avatar always allows.
fn mode_row<'a>(slot: ImageSlot, form: &CommunityForm) -> Element<'a, Message> {
    let open = form.locked.is_none();
    let (title, mode, has_picture, custom, descriptions, change, remove, error) = match slot {
        ImageSlot::Avatar => (
            AVATAR,
            form.avatar,
            form.has_avatar,
            form.rights.custom_avatar(),
            AVATAR_MODE_DESCRIPTIONS,
            CHANGE_AVATAR,
            REMOVE_AVATAR,
            form.errors.avatar.clone(),
        ),
        ImageSlot::Banner => (
            BANNER,
            form.banner,
            form.has_banner,
            form.rights.custom_banner(),
            BANNER_MODE_DESCRIPTIONS,
            CHANGE_BANNER,
            REMOVE_BANNER,
            form.errors.banner.clone(),
        ),
    };
    let options = [
        (AssetMode::Inherit, USE_GLOBAL_PROFILE, descriptions[0]),
        (AssetMode::Custom, USE_CUSTOM_IMAGE, descriptions[1]),
        (AssetMode::Unset, DONT_SHOW, descriptions[2]),
    ]
    .map(|(value, label, description)| form::RadioOption {
        value,
        label,
        description: Some(description),
        disabled: value == AssetMode::Custom && !custom,
    });
    let radios = form::radio_options(&options, Some(mode), !open, move |picked| match picked {
        AssetMode::Custom => Message::Change(slot),
        other => Message::Mode(slot, other),
    });
    let live = open && custom;
    let removable = open && (custom || slot == ImageSlot::Avatar);
    let buttons = (mode == AssetMode::Custom).then(|| {
        let mut buttons = vec![small(change, true, live.then_some(Message::Change(slot)))];
        if has_picture {
            buttons.push(small(
                remove,
                false,
                removable.then_some(Message::Remove(slot)),
            ));
        }
        iced::widget::Row::with_children(buttons).spacing(BUTTONS_GAP)
    });
    let unconfirmed = (slot == ImageSlot::Avatar && open && !custom)
        .then(|| note(CONFIRM_EMAIL_FOR_COMMUNITY_AVATAR));
    column![label(title), radios]
        .push(unconfirmed)
        .push(buttons)
        .push(error.map(error_text))
        .spacing(LABEL_GAP)
        .into()
}

/// "About me" of a community (`MyProfileTab.tsx:948-974`): the characters left of its
/// maximum (at most 320), the field with the global bio as its placeholder when there is
/// one; disabled and at half opacity without per-community profiles (spec §5.5).
fn community_bio_row<'a>(form: &CommunityForm) -> Element<'a, Message> {
    let per_guild = form.rights.per_guild;
    let alpha = if per_guild { 1.0 } else { 0.5 };
    let max = i64::try_from(form.bio_max).unwrap_or(i64::MAX);
    let used = i64::try_from(form.bio_length).unwrap_or(i64::MAX);
    let left = max.saturating_sub(used);
    let counter = text(left.to_string())
        .font(FONT_MONO)
        .size(COUNTER_SIZE)
        .line_height(Pixels(COUNTER_LINE_HEIGHT))
        .style(move |theme: &Theme| text::Style {
            color: Some(
                if left < COUNTER_NEAR {
                    theme.colors().status_danger
                } else {
                    theme.colors().text_tertiary
                }
                .scale_alpha(alpha),
            ),
        });
    let title = text(ABOUT_ME)
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .style(move |theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary.scale_alpha(alpha)),
        });
    let editor = multiline(&form.bio, form.bio_max, Message::CommunityBio)
        .without_counter()
        .min_rows(BIO_ROWS)
        .placeholder(form.bio_placeholder.as_deref().unwrap_or(BIO_PLACEHOLDER))
        .disabled(form.locked.is_some() || !per_guild)
        .faded(!per_guild);
    let line = text(BIO_DESCRIPTION)
        .size(NOTE_SIZE)
        .line_height(Pixels(NOTE_LINE_HEIGHT))
        .style(move |theme: &Theme| text::Style {
            color: Some(theme.colors().text_secondary.scale_alpha(alpha)),
        });
    column![
        row![container(title).width(Fill), counter].align_y(Center),
        editor
    ]
    .push(form.errors.bio.clone().map(error_text))
    .push(line)
    .spacing(BIO_DESCRIPTION_GAP)
    .into()
}

/// The preview card: the popout's card for the own user with the draft over it and the
/// pictures of picked files; what it sends does nothing.
fn preview<'a>(app: &'a App, state: &State, media: &media::State) -> Element<'a, Message> {
    let mut model = profile_edit::preview(app);
    // No footer button (`showMessageButton` is off in the preview), and until the own
    // profile arrives the card shows what the user object has.
    model.action = None;
    if model.load == ProfileLoad::Loading {
        model.load = ProfileLoad::Loaded;
    }
    profile_popout::card_with(
        &model,
        app,
        media,
        &pictures(state, app),
        &std::collections::BTreeSet::new(),
    )
    .map(|_| Message::Preview)
}

/// `fields` and the preview `card`: side by side from [`WIDE_FROM`], else stacked, the card
/// centred (`.contentLayout`, `.previewColumn`).
fn beside<'a>(
    fields: Element<'a, Message>,
    preview: Option<Element<'a, Message>>,
    width: f32,
) -> Element<'a, Message> {
    match preview {
        None => fields,
        Some(card) if width >= WIDE_FROM => {
            // The window is the panel, the navigation and the gutters (below the content's
            // maximum width).
            let window = width + super::nav::WIDTH + 2.0 * super::CONTENT_GUTTER;
            let gap = (window * 0.03).clamp(WIDE_GAP_MIN, WIDE_GAP_MAX);
            row![container(fields).width(Fill), container(card).width(Shrink)]
                .spacing(gap)
                .into()
        }
        Some(card) => column![fields, container(card).center_x(Fill)]
            .spacing(STACKED_GAP)
            .into(),
    }
}

/// The "Unclaimed account" alert, the "Profile type" selector and the section of the scope.
fn layout<'a>(
    panel: &ProfilePanel,
    preview: Option<Element<'a, Message>>,
    width: f32,
    media: Option<&media::State>,
) -> Element<'a, Message> {
    let page = &panel.page;
    // `profileCustomizationDescription`: why the form is disabled, in the description's
    // place (#1099); in a community scope with its own wording for the email.
    let section = match &panel.community {
        None => form::section(
            PROFILE_CUSTOMIZATION,
            Some(page.locked.unwrap_or(DESCRIPTION)),
            Some(beside(rows(page), preview, width)),
        ),
        Some(community) => {
            let (name, locked) = match community {
                CommunityPage::Ready(form) => (Some(form.guild_name.clone()), form.locked),
                CommunityPage::Loading | CommunityPage::Failed => (
                    panel
                        .scope
                        .communities
                        .iter()
                        .find(|choice| {
                            ProfileScope::Community(choice.guild_id) == panel.scope.selected
                        })
                        .map(|choice| choice.name.clone()),
                    page.locked.map(|line| {
                        if line == profile_edit::CONFIRM_EMAIL_TO_EDIT {
                            profile_edit::CONFIRM_EMAIL_TO_EDIT_COMMUNITY
                        } else {
                            line
                        }
                    }),
                ),
            };
            form::section(
                &customization_title(name.as_deref()),
                Some(locked.unwrap_or(DESCRIPTION)),
                Some(community_body(community, preview, width)),
            )
        }
    };
    let section: Element<'a, Message> = column![scope_selector(&panel.scope, media), section]
        .spacing(SELECTOR_GAP)
        .into();
    // The "Unclaimed account" alert above the form (#1099).
    match page.unclaimed {
        Some(message) => column![
            crate::screens::settings::system_shortcuts::warning_alert(
                Some(profile_edit::UNCLAIMED_ACCOUNT),
                message,
                None,
            ),
            section,
        ]
        .spacing(ROWS_GAP)
        .into(),
        None => section,
    }
}

/// The form column, in the original's order; every control disabled while the account may
/// not edit its profile (`isProfileCustomizationLocked`, #1099).
fn rows<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let open = page.locked.is_none();
    column![
        username_row(page),
        field(
            DISPLAY_NAME,
            synced(display_name_placeholder(page), &page.global_name)
                .on_input_maybe(open.then_some(Message::GlobalName)),
            page.errors.global_name.clone(),
        ),
        field(
            PRONOUNS,
            synced("", &page.pronouns).on_input_maybe(open.then_some(Message::Pronouns)),
            page.errors.pronouns.clone(),
        ),
        local_time_row(page),
        avatar_row(page),
        banner_row(page),
        Column::new()
            .push(
                color_field::view(
                    page.accent_color.unwrap_or(DEFAULT_ACCENT_COLOR),
                    Message::AccentColor,
                )
                .label(ACCENT_COLOR)
                .description(ACCENT_COLOR_DESCRIPTION)
                .reset_to(DEFAULT_ACCENT_COLOR, Message::AccentReset)
                .disabled(!open),
            )
            .push(page.errors.accent_color.clone().map(error_text))
            .spacing(LABEL_GAP),
        bio_row(page),
    ]
    .spacing(ROWS_GAP)
    .width(Fill)
    .into()
}

/// `.label` of the uploaders and of the username section.
fn label<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .into()
}

/// `.description`, `.inputFooter`: a muted line.
fn note<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(NOTE_SIZE)
        .line_height(Pixels(NOTE_LINE_HEIGHT))
        .style(palette::text::secondary)
        .into()
}

/// `Button small`, disabled without `on_press`.
fn small<'a>(label: &str, primary: bool, on_press: Option<Message>) -> Element<'a, Message> {
    let button = if primary {
        buttons::primary(label)
    } else {
        buttons::secondary(label)
    };
    button
        .width(Length::Shrink)
        .height(SMALL_BUTTON)
        .padding([0, 12])
        .on_press_maybe(on_press)
        .into()
}

/// A label over a row of small buttons (`.buttonGroup`), then the rest.
fn uploader<'a>(
    title: &str,
    buttons: Vec<Element<'a, Message>>,
    after: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut block = Column::new().push(label(title)).spacing(LABEL_GAP);
    if !buttons.is_empty() {
        // `.buttonGroup { margin-bottom: 0.75rem }`: what follows inside the block is that
        // far below (the column's own gap included).
        let bottom = if after.is_some() {
            BUTTONS_BOTTOM - LABEL_GAP
        } else {
            BUTTONS_BOTTOM
        };
        block = block.push(
            container(iced::widget::Row::with_children(buttons).spacing(BUTTONS_GAP)).padding(
                iced::Padding {
                    bottom,
                    ..iced::Padding::ZERO
                },
            ),
        );
    }
    block.push(after).into()
}

/// `UsernameSection`: the name and, on an instance with unique usernames, "Change username"
/// (spec §6.4; with tags the row shows the tag alone).
fn username_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let name = text(page.username.name.clone())
        .size(NOTE_SIZE)
        .line_height(Pixels(NOTE_LINE_HEIGHT));
    let actions = row![name]
        .push(page.username.can_change.then(|| {
            small(
                CHANGE_USERNAME,
                true,
                page.locked.is_none().then_some(Message::ChangeUsername),
            )
        }))
        .spacing(NAME_GAP)
        .align_y(Center);
    // `.actions { margin-bottom: 0.75rem }`.
    column![
        label(USERNAME),
        container(actions).padding(iced::Padding {
            bottom: BUTTONS_BOTTOM,
            ..iced::Padding::ZERO
        })
    ]
    .spacing(LABEL_GAP)
    .into()
}

/// "Profile local time" (`TimezoneProfileSettings`): a section of its own in the form column,
/// its line and "Edit profile local time", which opens [`local_time_modal`].
fn local_time_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    form::section(
        PROFILE_LOCAL_TIME,
        Some(LOCAL_TIME_SUMMARY),
        Some(
            Column::new()
                .push(
                    container(small(
                        EDIT_LOCAL_TIME,
                        false,
                        page.locked.is_none().then_some(Message::OpenLocalTime),
                    ))
                    .width(Shrink),
                )
                .push(page.errors.timezone.clone().map(error_text))
                .spacing(LABEL_GAP)
                .into(),
        ),
    )
}

/// `TimezoneProfileSettingsModal`: the privacy note, the time zone (a searchable list,
/// "Not set" first) with its help line, then who may see the local time; every change goes
/// into the form, saved with the bar. The switches are off and disabled while no zone is set;
/// "Everyone" on turns the other two on and disables them.
pub fn local_time_modal<'a>(page: &ProfilePage) -> Element<'a, Message> {
    use flaxative_core::profile_edit::time_zones::TIME_ZONES;
    use fluxer_proto::{
        PROFILE_FIELD_EVERYONE, PROFILE_FIELD_FRIENDS, PROFILE_FIELD_MUTUAL_GUILDS,
    };
    let mut choices = vec![form::Choice::new(None, NOT_SET)];
    choices.extend(TIME_ZONES.iter().map(|zone| {
        form::Choice::new(Some(zone.name.to_owned()), zone.label).keywords(zone.search)
    }));
    // A zone saved under another identifier of its group shows as its group's entry.
    let selected = page.timezone.as_deref().map(|saved| {
        flaxative_core::profile_edit::time_zone(saved)
            .map_or_else(|| saved.to_owned(), |zone| zone.name.to_owned())
    });
    let picker = column![
        label(TIME_ZONE),
        form::select(&choices, Some(&selected), Message::TimeZone),
        note(TIME_ZONE_HELP),
    ]
    .spacing(LABEL_GAP);
    let set = page.timezone.is_some();
    let has = |flag: u32| page.timezone_privacy & flag == flag;
    let everyone = has(PROFILE_FIELD_EVERYONE);
    let switch = |title: &str, description: &str, flag: u32, value: bool, enabled: bool| {
        let toggle = iced::widget::toggler(value)
            .size(20)
            .on_toggle_maybe(enabled.then_some(move |on| Message::LocalTimePrivacy(flag, on)));
        column![
            row![label(title), iced::widget::space().width(Fill), toggle].align_y(Center),
            note(description),
        ]
        .spacing(4)
    };
    let switches = column![
        switch(
            EVERYONE,
            EVERYONE_DESCRIPTION,
            PROFILE_FIELD_EVERYONE,
            set && everyone,
            set,
        ),
        switch(
            FRIENDS,
            FRIENDS_DESCRIPTION,
            PROFILE_FIELD_FRIENDS,
            set && (everyone || has(PROFILE_FIELD_FRIENDS)),
            set && !everyone,
        ),
        switch(
            COMMUNITY_MEMBERS,
            COMMUNITY_MEMBERS_DESCRIPTION,
            PROFILE_FIELD_MUTUAL_GUILDS,
            set && (everyone || has(PROFILE_FIELD_MUTUAL_GUILDS)),
            set && !everyone,
        ),
    ]
    .spacing(16);
    let content = column![
        modal::description(TIME_ZONE_PRIVACY_NOTE.to_owned()),
        picker,
        switches,
    ]
    .spacing(16);
    modal::card(
        PROFILE_LOCAL_TIME,
        Some(Message::CloseLocalTime),
        content.into(),
        Vec::new(),
        modal::SMALL,
    )
}

fn avatar_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let open = page.locked.is_none();
    let mut buttons = vec![small(
        CHANGE_AVATAR,
        true,
        open.then_some(Message::Change(ImageSlot::Avatar)),
    )];
    if page.has_avatar {
        buttons.push(small(
            REMOVE_AVATAR,
            false,
            open.then_some(Message::Remove(ImageSlot::Avatar)),
        ));
    }
    uploader(AVATAR, buttons, page.errors.avatar.clone().map(error_text))
}

/// `BannerUploader` with `hideUploadWhenMissingEntitlement`: without the grant, no "Change
/// banner" and the instance's sentence.
fn banner_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let open = page.locked.is_none();
    let mut buttons = Vec::new();
    if page.limits.banner {
        buttons.push(small(
            CHANGE_BANNER,
            true,
            open.then_some(Message::Change(ImageSlot::Banner)),
        ));
    }
    if page.has_banner {
        buttons.push(small(
            REMOVE_BANNER,
            false,
            open.then_some(Message::Remove(ImageSlot::Banner)),
        ));
    }
    let sentence = (!page.limits.banner).then(|| note(BANNERS_NOT_ENABLED));
    let error = page.errors.banner.clone().map(error_text);
    let after = match (sentence, error) {
        (Some(sentence), Some(error)) => Some(column![sentence, error].spacing(LABEL_GAP).into()),
        (sentence, error) => sentence.or(error),
    };
    uploader(BANNER, buttons, after)
}

/// `BioEditor`: "About me" with the characters left (in UTF-16 units, as the server counts),
/// the plain multi-line field, and the line under it.
fn bio_row<'a>(page: &ProfilePage) -> Element<'a, Message> {
    let max = i64::try_from(page.limits.bio_max).unwrap_or(i64::MAX);
    let used = i64::try_from(page.bio_length).unwrap_or(i64::MAX);
    let left = max.saturating_sub(used);
    let counter = text(left.to_string())
        .font(FONT_MONO)
        .size(COUNTER_SIZE)
        .line_height(Pixels(COUNTER_LINE_HEIGHT))
        .style(move |theme: &Theme| text::Style {
            color: Some(if left < COUNTER_NEAR {
                theme.colors().status_danger
            } else {
                theme.colors().text_tertiary
            }),
        });
    // The store cuts the text at the limit in UTF-16 units; the field's own cut (in
    // characters) only keeps typing from running far past it.
    let editor = multiline(&page.bio, page.limits.bio_max, Message::Bio)
        .without_counter()
        .min_rows(BIO_ROWS)
        .placeholder(BIO_PLACEHOLDER)
        .disabled(page.locked.is_some());
    column![
        row![container(label(ABOUT_ME)).width(Fill), counter].align_y(Center),
        editor,
    ]
    .push(page.errors.bio.clone().map(error_text))
    .push(note(BIO_DESCRIPTION))
    // `.labelContainer` above the field, `.description { margin-top: 0.5rem }` under it.
    .spacing(BIO_DESCRIPTION_GAP)
    .into()
}

/// `.artSlot { width: 2.5rem; height: 1.5rem }`, `.art { 1.5rem }`, `.list { gap: 1rem }`,
/// `.item`, `.row { gap: 0.75rem }`, `.variants { padding-inline-start: 3.25rem }`.
const BADGE_ART_SLOT: f32 = 40.0;
const BADGE_ART: f32 = 24.0;
const BADGE_LIST_GAP: f32 = 16.0;
const BADGE_ITEM_GAP: f32 = 12.0;
const BADGE_INDENT: f32 = 52.0;

/// The "Badges" section (`ProfileBadgeSettings.tsx`, #1095): its title and line, then the
/// spinner, the failure with "Try again", "You don't have any badges yet.", or a row per
/// badge (its art, its label, its switch) with its variants under it while it is shown.
/// The art comes from `media` once loaded; without it, the caption.
pub fn badges_view<'a>(
    section: &flaxative_core::selectors::profile_edit::BadgesSection,
    media: Option<&media::State>,
) -> Element<'a, Message> {
    use flaxative_core::selectors::profile_edit::{
        BADGES, BADGES_DESCRIPTION, BADGES_LOAD_FAILED, BadgesSection, NO_BADGES, TRY_AGAIN,
        VISIONARY_NUMBER_NEEDS_VISIONARY,
    };
    let body: Element<'a, Message> = match section {
        BadgesSection::Loading => note(crate::screens::main::personal_banner::LOADING),
        BadgesSection::Failed => row![
            note(BADGES_LOAD_FAILED),
            small(TRY_AGAIN, false, Some(Message::RetryBadges)),
        ]
        .spacing(BADGE_ITEM_GAP)
        .align_y(Center)
        .into(),
        BadgesSection::Empty => note(NO_BADGES),
        BadgesSection::Loaded(rows) => Column::with_children(rows.iter().map(|badge| {
            let key = badge.key.clone();
            let switch = iced::widget::toggler(badge.shown).size(20).on_toggle_maybe(
                badge
                    .enabled
                    .then_some(move |on| Message::BadgeShown(key.clone(), on)),
            );
            let line = row![
                container(badge_art(&badge.badge, media))
                    .center(Length::Fixed(BADGE_ART_SLOT))
                    .height(BADGE_ART),
                text(badge.badge.label.clone())
                    .size(LABEL_SIZE)
                    .line_height(Pixels(LABEL_LINE_HEIGHT))
                    .font(FONT_SANS_MEDIUM)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .width(Fill),
                switch,
            ]
            .spacing(BADGE_ITEM_GAP)
            .align_y(Center);
            let mut item = Column::new().spacing(BADGE_ITEM_GAP).push(line);
            if badge.needs_visionary {
                item = item.push(indented(note(VISIONARY_NUMBER_NEEDS_VISIONARY)));
            }
            for variant in &badge.variants {
                let which = variant.variant;
                let toggle = iced::widget::toggler(variant.on).size(20).on_toggle_maybe(
                    variant
                        .enabled
                        .then_some(move |on| Message::BadgeVariant(which, on)),
                );
                let mut texts = Column::new().push(
                    text(variant.label.clone())
                        .size(LABEL_SIZE)
                        .line_height(Pixels(LABEL_LINE_HEIGHT))
                        .font(FONT_SANS_MEDIUM),
                );
                if let Some(description) = &variant.description {
                    texts = texts.push(note(description));
                }
                item = item.push(indented(
                    row![texts.width(Fill), toggle]
                        .spacing(BADGE_ITEM_GAP)
                        .align_y(Center)
                        .into(),
                ));
            }
            item.into()
        }))
        .spacing(BADGE_LIST_GAP)
        .into(),
    };
    form::section(BADGES, Some(BADGES_DESCRIPTION), Some(body))
}

/// `content` under the badge's art (`padding-inline-start: 3.25rem`).
fn indented<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .padding(iced::Padding {
            left: BADGE_INDENT,
            ..iced::Padding::ZERO
        })
        .width(Fill)
        .into()
}

/// `BadgeArt`: the image, 1.5 rem high and as wide as its ratio, or the caption
/// (`--brand-primary-light`, bold, 1 rem).
fn badge_art<'a>(
    badge: &flaxative_core::selectors::profile::ProfileBadgeView,
    media: Option<&media::State>,
) -> Element<'a, Message> {
    #[expect(clippy::cast_possible_truncation, reason = "a clamped ratio")]
    let width = BADGE_ART
        * badge
            .aspect_ratio
            .map_or(1.0, |ratio| ratio.clamp(0.25, 8.0) as f32);
    let picture = badge
        .image
        .as_deref()
        .and_then(|url| url::Url::parse(url).ok())
        .zip(media)
        .and_then(|(still, media)| {
            media.image(
                &flaxative_core::media_urls::MediaImage {
                    still,
                    animated: None,
                },
                media::Animate::No,
            )
        });
    match (picture, &badge.caption) {
        (Some(handle), _) => iced::widget::image(handle)
            .width(width.min(BADGE_ART_SLOT))
            .height(BADGE_ART)
            .content_fit(iced::ContentFit::Contain)
            .into(),
        (None, Some(caption)) => text(caption.clone())
            .size(16.0)
            .font(iced::Font {
                weight: iced::font::Weight::Bold,
                ..crate::theme::fonts::FONT_SANS
            })
            .wrapping(text::Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(palette::brand_accent(theme)),
            })
            .into(),
        (None, None) => iced::widget::space()
            .width(BADGE_ART)
            .height(BADGE_ART)
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use super::keeps_its_bytes;

    #[test]
    fn animated_pictures_are_told_by_their_bytes() {
        assert!(keeps_its_bytes(b"GIF89a\x01\x00\x01\x00"));
        assert!(keeps_its_bytes(b"GIF87a\x01\x00\x01\x00"));
        // A PNG with `acTL` before `IDAT` is animated; without it, still.
        let chunk = |kind: &[u8], data: &[u8]| {
            let mut out = u32::try_from(data.len())
                .expect("small")
                .to_be_bytes()
                .to_vec();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            out.extend_from_slice(&[0, 0, 0, 0]);
            out
        };
        let png = |chunks: &[Vec<u8>]| {
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            for chunk in chunks {
                out.extend_from_slice(chunk);
            }
            out
        };
        let header = chunk(b"IHDR", &[0; 13]);
        let actl = chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]);
        let idat = chunk(b"IDAT", &[1, 2, 3]);
        assert!(keeps_its_bytes(&png(&[
            header.clone(),
            actl.clone(),
            idat.clone()
        ])));
        assert!(!keeps_its_bytes(&png(&[header.clone(), idat.clone()])));
        assert!(!keeps_its_bytes(&png(&[header, idat, actl])));
        // A truncated or lying length does not panic.
        assert!(!keeps_its_bytes(b"\x89PNG\r\n\x1a\n\xff\xff\xff\xffIHDR"));
        // WebP: `VP8X` with the animation flag.
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0".to_vec();
        webp.extend_from_slice(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(keeps_its_bytes(&webp));
        webp[20] = 0;
        assert!(!keeps_its_bytes(&webp));
        assert!(!keeps_its_bytes(b""));
    }
}
