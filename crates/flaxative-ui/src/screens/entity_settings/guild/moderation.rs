//! The community Moderation tab (Server administration spec §3.3; `GT/GuildModerationTab.tsx`,
//! `GuildModerationTab.module.css`, `ui/radio_group/RadioGroup.module.css`).
//!
//! ```text
//! Member verification
//!   Choose what members must have …
//!   ( ) None     No verification is required.
//!   ( ) Low      Requires a verified email address.          (labels coloured as the
//!   ( ) Medium   Requires a verified email address and …      original's)
//!   ( ) High     Requires everything in medium, …
//! Content filtering
//!   Automatically screen messages …
//!   ( ) Off / Filter members without roles / Filter everyone
//! 2FA requirement                                              (the owner only)
//!   Require two-factor authentication …
//!   Require 2FA for moderation actions                (switch)
//! Name banners                  (personal name banners, with MANAGE_GUILD)
//!   Show members' own banners                                  (switch)
//!   Members can upload a banner of their own …
//!   Show flag banners                                          (switch, flag banners)
//!   Show banners from other communities                        (switch, #1541)
//!   Let members wear this community's banners elsewhere        (switch, #1541)
//! Banners from other communities           (member cosmetics, with MANAGE_GUILD)
//!   Members can't wear these banners here. …
//!   [still] Fireflies                                      [Remove]
//!           1560000000000000302
//! ```
//!
//! What the page shows is the store's [`ModerationModel`]; a pick is a [`FieldEdit`] of the
//! tab's form, sent with "Save changes" on the bar. A discoverable community cannot pick
//! "None" and its content filter is "Filter everyone", disabled, as the original. The
//! mature-content section is sub-project 10's and is not drawn. The original's username
//! sign-in variants of the helper texts (`RuntimeConfig.usesUsernameSignIn`) are not known
//! to this client, which shows the email ones.
//!
//! "Banners from other communities" (Member cosmetics plan Task 32; spec §5.8, §6.3) is
//! drawn only while the account's server has member cosmetics and the user may block
//! banners here ([`blocked_banners`]): the banners the community refuses, as the store last
//! heard its blocklist (fetched when the settings open), each with "Remove", which saves
//! the list without it at once (not through the bar). A banner is added from a member's
//! menu ("Block this banner here"). Each row shows the banner's still picture and name where a
//! list of the store has it ("Unknown banner" otherwise), its id muted under it; opening the
//! tab asks for those lists ([`sync`]). Without the capability the page is as before.
//!
//! "Name banners" (personal name banners client plan Task 9; spec §8.3) is drawn only while
//! the account's server has personal name banners (`ModerationModel::name_banners`; the tab
//! itself needs `MANAGE_GUILD`): "Show members' own banners" is an edit of the tab's form
//! (`FieldEdit::ShowPersonalBanners`), sent with "Save changes" as bit 0 of `nameplate_flags`,
//! the other bits left to the server; its description is a line of text under it. While the
//! connection is not live the switch is off for edits.

use flaxative_core::admin::guild::ModerationModel;
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction};
use flaxative_core::channel_create::UNEXPECTED_ERROR;
use flaxative_core::cosmetics::{CosmeticsError, GuildNameplates, permissions};
use flaxative_core::{App, UserAction};
use fluxer_proto::{ExplicitContentFilter, Snowflake, VerificationLevel};
use iced::widget::text::LineHeight;
use iced::widget::{Column, button, column, container, row, space, text, toggler};
use iced::{Color, Fill, Padding, Pixels, border};

use crate::Element;
use crate::theme::fonts::{FONT_SANS_ITALIC, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{Theme, palette};
use crate::widgets::tooltip::tooltip_for;

/// The section titles and descriptions.
pub const MEMBER_VERIFICATION: &str = "Member verification";
pub const MEMBER_VERIFICATION_DESCRIPTION: &str = "Choose what members must have before they can post or DM community members. Members with roles can bypass these checks. For public spaces, we recommend enabling verification.";
pub const VERIFICATION_DISCOVERY: &str = "Communities listed in Explore need at least email verification. You can't pick \"None\" while your community is listed in Explore.";
pub const CONTENT_FILTERING: &str = "Content filtering";
pub const CONTENT_FILTERING_DESCRIPTION: &str =
    "Automatically screen messages for explicit content in channels not marked for mature content.";
pub const CONTENT_FILTER_DISCOVERY: &str = "Communities listed in Explore must scan messages from all members. You can't change this setting while your community is listed in Explore.";
pub const TWO_FACTOR_REQUIREMENT: &str = "2FA requirement";
pub const TWO_FACTOR_DESCRIPTION: &str = "Require two-factor authentication for moderators before they can ban, kick, time out, or remove messages.";
pub const REQUIRE_TWO_FACTOR: &str = "Require 2FA for moderation actions";
/// Personal name banners: the group above the blocked banners, its switch and its description
/// (spec §8.3, word for word).
pub const NAME_BANNERS: &str = "Name banners";
pub const SHOW_PERSONAL_BANNERS: &str = "Show members' own banners";
/// Why the switch is off for edits while the connection is not live (its tooltip; a new
/// string, review nit of personal name banners).
pub const NAME_BANNERS_NOT_LIVE: &str = "You can change this once you're connected again.";
/// The flag banners switch (flag banners, #1528; new strings), the second row of "Name
/// banners": bit 2 of `nameplate_flags`, inverted.
pub const SHOW_FLAG_BANNERS: &str = "Show flag banners";
pub const SHOW_FLAG_BANNERS_DESCRIPTION: &str = "Members can wear the flag of a country or region behind their name. Turn this off to show their banner instead here. Choices are kept.";
/// "Show banners from other communities" (#1541, bit 1 of `nameplate_flags`, inverted).
pub const SHOW_EXTERNAL_BANNERS: &str = "Show banners from other communities";
pub const SHOW_EXTERNAL_BANNERS_DESCRIPTION: &str = "Members can wear a banner from another community they belong to. Turn this off to show no banner from other communities here. Choices are kept.";
/// "Members may wear this community's banners in other communities" (#1541, bit 4, inverted).
pub const SHARE_BANNERS: &str = "Let members wear this community's banners elsewhere";
pub const SHARE_BANNERS_DESCRIPTION: &str = "Members can wear this community's banners in their other communities, where people outside it see the picture. Turning this off takes them off everywhere else.";
/// The community tags switch (#1530; new strings): bit 3 of `nameplate_flags`, inverted, under
/// its own heading.
pub const COMMUNITY_TAGS: &str = "Community tags";
pub const SHOW_OTHER_TAGS: &str = "Show other communities' tags";
pub const SHOW_OTHER_TAGS_DESCRIPTION: &str = "Members can wear the tag of another community after their name. Turn this off to show only this community's tag here. Choices are kept.";
pub const SHOW_PERSONAL_BANNERS_DESCRIPTION: &str = "Members can upload a banner of their own and wear it in every community that shows them. Turn this off to show only instance and community banners here. Choices are kept.";
/// Member cosmetics: the blocked banners' section (its title is the spec's), its empty
/// state, and each row's button.
pub const BLOCKED_BANNERS: &str = "Banners from other communities";
pub const BLOCKED_BANNERS_DESCRIPTION: &str = "Members can't wear these banners here, and anyone wearing one here loses it. To block a banner, right-click a member who wears it and choose \"Block this banner here\".";
pub const NO_BLOCKED_BANNERS: &str = "No banners are blocked.";
pub const REMOVE_BLOCKED_BANNER: &str = "Remove";
/// A blocked banner no list of the store names (its id under it, muted).
pub const UNKNOWN_BANNER: &str = flaxative_core::selectors::cosmetics::UNKNOWN_BANNER;
/// What a refused reset or blocklist change says, beside the server's own message.
pub const BLOCKED_ERROR: &str = "This community blocks that banner.";
pub const UNKNOWN_ERROR: &str = crate::screens::main::cosmetics_picker::UNKNOWN_SAVE;
/// A 429 that named no wait; one that did says how long ([`cosmetics_picker::rate_limited_text`](crate::screens::main::cosmetics_picker::rate_limited_text)).
pub const RATE_LIMITED_ERROR: &str = crate::screens::main::cosmetics_picker::RATE_LIMITED_SAVE;

/// The verification levels: value, name, helper text, the name's colour.
pub const VERIFICATION_LEVELS: [(VerificationLevel, &str, &str, Option<Color>); 4] = [
    (
        VerificationLevel::None,
        "None",
        "No verification is required.",
        None,
    ),
    (
        VerificationLevel::Low,
        "Low",
        "Requires a verified email address.",
        Some(GREEN),
    ),
    (
        VerificationLevel::Medium,
        "Medium",
        "Requires a verified email address and an account that's at least 5 minutes old.",
        Some(AMBER),
    ),
    (
        VerificationLevel::High,
        "High",
        "Requires everything in medium, plus being a member of the community for at least 10 minutes.",
        Some(ORANGE),
    ),
];

/// The content filter: value, name, helper text, the name's colour.
pub const CONTENT_FILTERS: [(ExplicitContentFilter, &str, &str, Option<Color>); 3] = [
    (
        ExplicitContentFilter::Disabled,
        "Off",
        "Let the community self-moderate",
        None,
    ),
    (
        ExplicitContentFilter::MembersWithoutRoles,
        "Filter members without roles",
        "Suggested for most communities",
        Some(AMBER),
    ),
    (
        ExplicitContentFilter::AllMembers,
        "Filter everyone",
        "Maximum protection for family-friendly spaces",
        Some(RED),
    ),
];

/// The colours of `colorizeLabel`.
const GREEN: Color = palette::GREEN_500;
const AMBER: Color = palette::AMBER_500;
const ORANGE: Color = palette::ORANGE_500;
const RED: Color = palette::RED_500;

/// `.container { gap: 3rem }`, `.section { gap: 1rem }`.
const SECTIONS_GAP: f32 = 48.0;
const SECTION_GAP: f32 = 16.0;
/// `.sectionTitle { font-size: 1.125rem; line-height: 1.75rem }`.
const TITLE_SIZE: f32 = 18.0;
const TITLE_LINE: f32 = 28.0;
/// `.sectionDescription { font-size: 0.875rem; line-height: 1.25rem }`.
const DESCRIPTION_SIZE: f32 = 14.0;
const DESCRIPTION_LINE: f32 = 20.0;
/// `.group { gap: var(--spacing-1-5) }`; `.radioGroupOption { gap: var(--spacing-2);
/// padding: var(--spacing-1) 0 }`; `.stack { gap: var(--spacing-1) }`.
const OPTIONS_GAP: f32 = 6.0;
const OPTION_GAP: f32 = 8.0;
const OPTION_PADDING: f32 = 4.0;
const STACK_GAP: f32 = 4.0;
/// `--radio-indicator-size: 1.125rem`, `margin-top: 0.125rem`; the dot is `r = 8` of the
/// 40-unit circle.
const INDICATOR: f32 = 18.0;
const INDICATOR_TOP: f32 = 2.0;
const DOT: f32 = INDICATOR * 16.0 / 40.0;
/// `.labelText { font-size: 0.9375rem; line-height: 1.4 }`, `.description { font-size:
/// 0.875rem; line-height: 1.4 }`.
const LABEL_SIZE: f32 = 15.0;
const HELPER_SIZE: f32 = 14.0;
/// A blocked banner's still: 5:1, as stored.
const STILL_WIDTH: f32 = 120.0;
const STILL_HEIGHT: f32 = 24.0;
const STILL_RADIUS: f32 = 4.0;
/// `.radioGroupOption[data-disabled] { opacity: 0.55 }`.
const DISABLED_ALPHA: f32 = 0.55;

/// What the user did on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Verification(VerificationLevel),
    ContentFilter(ExplicitContentFilter),
    RequireTwoFactor(bool),
    /// "Show members' own banners" (personal name banners).
    ShowPersonalBanners(bool),
    /// "Show flag banners" (flag banners, #1528).
    ShowFlagBanners(bool),
    /// "Show other communities' tags" (community tags, #1530).
    ShowOtherTags(bool),
    /// "Show banners from other communities" (#1541).
    ShowExternalBanners(bool),
    /// "Let members wear this community's banners elsewhere" (#1541).
    ShareBanners(bool),
    /// "Remove" on a blocked banner (member cosmetics).
    Unblock(Snowflake),
}

/// "Banners from other communities" as the page draws it (member cosmetics).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedBanners {
    pub guild_id: Snowflake,
    /// The blocked banners, by id.
    pub rows: Vec<BlockedBanner>,
    /// Why the last reset or blocklist change was refused.
    pub error: Option<String>,
}

/// One blocked banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedBanner {
    pub id: Snowflake,
    /// Its name, when a list the store holds names it (the catalogue, or the banners of a
    /// community the user is in); the blocklist itself has only ids.
    pub name: Option<String>,
    /// Its pictures, when a list the store holds has it.
    pub banner: Option<flaxative_core::selectors::cosmetics::RowBanner>,
}

/// The still pictures "Banners from other communities" shows, at the scale banners are
/// decoded at, for the shell to ask for with the other banners; empty while the section is
/// not shown.
#[must_use]
pub fn wanted(app: &App, media: &crate::screens::main::media::State) -> Vec<url::Url> {
    let Some(blocked) = open_section(app) else {
        return Vec::new();
    };
    let scale = crate::screens::main::media::banner_scale(app, media);
    let mut urls: Vec<url::Url> = Vec::new();
    for banner in blocked.rows.iter().filter_map(|row| row.banner.as_ref()) {
        let still = banner.still_at(scale);
        if !urls.contains(still) {
            urls.push(still.clone());
        }
    }
    urls
}

/// "Banners from other communities" of the open community settings, while their Moderation
/// tab shows it.
fn open_section(app: &App) -> Option<BlockedBanners> {
    let open = app.admin.guild_settings.as_ref()?;
    if open.tab != flaxative_core::admin::guild::GuildTab::Moderation {
        return None;
    }
    blocked_banners(app, open.guild_id)
}

/// What opening Moderation asks the store for: the catalogue and the banner lists of the
/// user's communities (`OpenCosmeticsPicker`), which name the blocked banners and give
/// their pictures; only where the section shows (the capability and `MANAGE_GUILD`).
/// `fetched` is the community it was asked for since its Moderation tab opened.
pub fn sync(fetched: &mut Option<Snowflake>, app: &App) -> Vec<UserAction> {
    let shown = open_section(app).map(|blocked| blocked.guild_id);
    if shown.is_none() || shown != *fetched {
        *fetched = shown;
        if let Some(guild) = shown {
            return vec![UserAction::OpenCosmeticsPicker(guild)];
        }
    }
    Vec::new()
}

/// "Banners from other communities" of `guild_id`: `None` while the account's server has no
/// member cosmetics, or when the user may not block banners there (`MANAGE_GUILD`).
#[must_use]
pub fn blocked_banners(app: &App, guild_id: Snowflake) -> Option<BlockedBanners> {
    if !permissions::can_block(app, guild_id) {
        return None;
    }
    // The pictures of every banner a list of the store holds (the catalogue, the user's
    // communities), by id.
    let pictures: Vec<(Snowflake, flaxative_core::selectors::cosmetics::RowBanner)> =
        flaxative_core::selectors::cosmetics::picker_banners(app, guild_id)
            .into_iter()
            .flat_map(|section| section.items)
            .filter_map(|item| Some((item.id?, item.banner?)))
            .collect();
    let rows = flaxative_core::selectors::cosmetics::blocked_banners(app, guild_id)
        .into_iter()
        .map(|id| BlockedBanner {
            id,
            name: banner_name(app, id),
            banner: pictures
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, banner)| banner.clone()),
        })
        .collect();
    Some(BlockedBanners {
        guild_id,
        rows,
        error: app
            .cosmetics
            .moderation_error(guild_id)
            .map(|error| error_text(error, app.notif_settings.now())),
    })
}

/// The name of banner `id`, if the catalogue or a loaded community list has it (and it is
/// not blank).
#[must_use]
pub fn banner_name(app: &App, id: Snowflake) -> Option<String> {
    let cosmetics = &app.cosmetics;
    let instance = cosmetics
        .catalogue
        .loaded()
        .into_iter()
        .flat_map(|catalogue| catalogue.nameplates.iter());
    let communities = cosmetics
        .guild_lists
        .values()
        .filter_map(GuildNameplates::nameplates)
        .flatten();
    instance
        .chain(communities)
        .find(|plate| plate.id == id)
        .map(|plate| plate.name.clone())
        .filter(|name| !name.trim().is_empty())
}

/// A refused reset or blocklist change as the page shows it.
#[must_use]
pub fn error_text(error: &CosmeticsError, now: fluxer_proto::Timestamp) -> String {
    match error {
        CosmeticsError::Blocked => BLOCKED_ERROR.to_owned(),
        CosmeticsError::Unknown => UNKNOWN_ERROR.to_owned(),
        CosmeticsError::RateLimited { .. } => {
            crate::screens::main::cosmetics_picker::rate_limited_text(error.retry_in(now))
        }
        CosmeticsError::Other(message) if !message.trim().is_empty() => message.clone(),
        CosmeticsError::Other(_) => UNEXPECTED_ERROR.to_owned(),
        // Only the personal banner requests answer these (personal name banners).
        CosmeticsError::MaxPersonal => flaxative_core::cosmetics::personal::PERSONAL_MAX.to_owned(),
        CosmeticsError::Busy { .. } => {
            flaxative_core::cosmetics::personal::PERSONAL_BUSY.to_owned()
        }
    }
}

/// The edit of the tab's form for `message`; "Remove" on a blocked banner saves the
/// community's blocklist without it, as last sent while a save is on its way, else as the
/// store last heard it.
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    let edit = match message {
        Message::Verification(level) => FieldEdit::VerificationLevel(level),
        Message::ContentFilter(filter) => FieldEdit::ContentFilter(filter),
        Message::RequireTwoFactor(on) => FieldEdit::RequireTwoFactor(on),
        Message::ShowPersonalBanners(on) => FieldEdit::ShowPersonalBanners(on),
        Message::ShowFlagBanners(on) => FieldEdit::ShowFlagBanners(on),
        Message::ShowOtherTags(on) => FieldEdit::ShowOtherTags(on),
        Message::ShowExternalBanners(on) => FieldEdit::ShowExternalBanners(on),
        Message::ShareBanners(on) => FieldEdit::ShareBanners(on),
        Message::Unblock(id) => {
            let Some(guild) = app.admin.guild_settings.as_ref().map(|open| open.guild_id) else {
                return Vec::new();
            };
            // On the list a save still on its way sent, as a block builds on it: a removal
            // or block sent before its answer is not undone.
            if !app.cosmetics_supported() {
                return Vec::new();
            }
            let Some(ids) = app.cosmetics.blocklist_base(guild) else {
                return Vec::new();
            };
            if !ids.contains(&id) {
                return Vec::new();
            }
            return vec![UserAction::SetNameplateBlocklist {
                guild,
                ids: ids.iter().copied().filter(|known| *known != id).collect(),
            }];
        }
    };
    vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(edit)))]
}

/// The page; `blocked` is "Banners from other communities" when it is shown.
pub fn view<'a>(
    app: &App,
    model: &ModerationModel,
    blocked: Option<&BlockedBanners>,
    media: &crate::screens::main::media::State,
) -> Element<'a, Message> {
    let discoverable = model.discoverable;
    let verification = VERIFICATION_LEVELS.iter().fold(
        Column::new().spacing(OPTIONS_GAP),
        |group, &(value, name, helper, color)| {
            let enabled = !(discoverable && value == VerificationLevel::None);
            group.push(option(
                name,
                helper,
                color,
                model.verification_level == value,
                enabled.then_some(Message::Verification(value)),
            ))
        },
    );
    let filters = CONTENT_FILTERS.iter().fold(
        Column::new().spacing(OPTIONS_GAP),
        |group, &(value, name, helper, color)| {
            group.push(option(
                name,
                helper,
                color,
                model.explicit_content_filter == value,
                (!discoverable).then_some(Message::ContentFilter(value)),
            ))
        },
    );
    let mut page = Column::new()
        .spacing(SECTIONS_GAP)
        .push(section(
            MEMBER_VERIFICATION,
            &[MEMBER_VERIFICATION_DESCRIPTION],
            discoverable.then_some(VERIFICATION_DISCOVERY),
            verification.into(),
        ))
        .push(section(
            CONTENT_FILTERING,
            &[CONTENT_FILTERING_DESCRIPTION],
            discoverable.then_some(CONTENT_FILTER_DISCOVERY),
            filters.into(),
        ));
    if let Some(switch) = &model.two_factor {
        page = page.push(section(
            TWO_FACTOR_REQUIREMENT,
            &[TWO_FACTOR_DESCRIPTION],
            None,
            two_factor(switch.on, switch.disabled),
        ));
    }
    // "Name banners": members' own banners, then flags (flag banners, #1528), then banners of
    // other communities and this community's own elsewhere (#1541), each only on a server with
    // the feature.
    let switches: Vec<Element<'a, Message>> = [
        model.name_banners.map(|switch| {
            name_banners(
                SHOW_PERSONAL_BANNERS,
                SHOW_PERSONAL_BANNERS_DESCRIPTION,
                switch.on,
                switch.live,
                Message::ShowPersonalBanners,
            )
        }),
        model.flag_banners.map(|switch| {
            name_banners(
                SHOW_FLAG_BANNERS,
                SHOW_FLAG_BANNERS_DESCRIPTION,
                switch.on,
                switch.live,
                Message::ShowFlagBanners,
            )
        }),
        model.external_banners.map(|switch| {
            name_banners(
                SHOW_EXTERNAL_BANNERS,
                SHOW_EXTERNAL_BANNERS_DESCRIPTION,
                switch.on,
                switch.live,
                Message::ShowExternalBanners,
            )
        }),
        model.share_banners.map(|switch| {
            name_banners(
                SHARE_BANNERS,
                SHARE_BANNERS_DESCRIPTION,
                switch.on,
                switch.live,
                Message::ShareBanners,
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !switches.is_empty() {
        page = page.push(section(
            NAME_BANNERS,
            &[],
            None,
            iced::widget::Column::with_children(switches)
                .spacing(SECTION_SWITCH_GAP)
                .into(),
        ));
    }
    // "Community tags" (#1530), only on a server with them.
    if let Some(switch) = model.other_tags {
        page = page.push(section(
            COMMUNITY_TAGS,
            &[],
            None,
            name_banners(
                SHOW_OTHER_TAGS,
                SHOW_OTHER_TAGS_DESCRIPTION,
                switch.on,
                switch.live,
                Message::ShowOtherTags,
            ),
        ));
    }
    if let Some(blocked) = blocked {
        page = page.push(section(
            BLOCKED_BANNERS,
            &[BLOCKED_BANNERS_DESCRIPTION],
            None,
            blocked_list(app, blocked, media),
        ));
    }
    page.width(Fill).into()
}

/// The blocked banners, one row each (the name, or the id, then the id muted, and
/// "Remove"), the empty state without any, the refusal of the last change under them.
fn blocked_list<'a>(
    app: &App,
    blocked: &BlockedBanners,
    media: &crate::screens::main::media::State,
) -> Element<'a, Message> {
    let scale = crate::screens::main::media::banner_scale(app, media);
    let mut list = Column::new().spacing(OPTIONS_GAP);
    if blocked.rows.is_empty() {
        list = list.push(description_text(NO_BLOCKED_BANNERS, false));
    }
    for banner in &blocked.rows {
        let id = banner.id.to_string();
        let label = Column::new().spacing(STACK_GAP).width(Fill).push(
            text(
                banner
                    .name
                    .clone()
                    .unwrap_or_else(|| UNKNOWN_BANNER.to_owned()),
            )
            .size(LABEL_SIZE)
            .line_height(LineHeight::Relative(1.4))
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
        );
        let label = label.push(
            text(id)
                .size(HELPER_SIZE)
                .line_height(LineHeight::Relative(1.4))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        );
        let picture = banner
            .banner
            .as_ref()
            .and_then(|pictures| media.images.get(pictures.still_at(scale)))
            .cloned();
        list = list.push(
            row![
                blocked_still(picture),
                label,
                crate::widgets::button::secondary(REMOVE_BLOCKED_BANNER)
                    .on_press(Message::Unblock(banner.id)),
            ]
            .spacing(OPTION_GAP)
            .padding([OPTION_PADDING, 0.0])
            .align_y(iced::Center),
        );
    }
    if let Some(error) = &blocked.error {
        list = list.push(
            text(error.clone())
                .size(HELPER_SIZE)
                .line_height(LineHeight::Relative(1.4))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().status_danger),
                }),
        );
    }
    list.width(Fill).into()
}

/// A blocked banner's still picture, small, or its empty slot while it is not known or has
/// not loaded.
fn blocked_still<'a>(picture: Option<iced::widget::image::Handle>) -> Element<'a, Message> {
    let content: Element<'a, Message> = match picture {
        Some(handle) => iced::widget::image(handle)
            .content_fit(iced::ContentFit::Cover)
            .width(STILL_WIDTH)
            .height(STILL_HEIGHT)
            .border_radius(crate::theme::view_corner(STILL_RADIUS))
            .into(),
        None => iced::widget::space()
            .width(STILL_WIDTH)
            .height(STILL_HEIGHT)
            .into(),
    };
    iced::widget::container(content)
        .width(STILL_WIDTH)
        .height(STILL_HEIGHT)
        .style(|theme: &Theme| iced::widget::container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            border: iced::border::rounded(STILL_RADIUS),
            ..iced::widget::container::Style::default()
        })
        .into()
}

/// `.section`: the title, its descriptions (the italic notice last), the content.
fn section<'a>(
    title: &str,
    descriptions: &[&str],
    notice: Option<&str>,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    let mut column = Column::new().spacing(SECTION_GAP).push(
        text(title.to_owned())
            .size(TITLE_SIZE)
            .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
            .font(FONT_SANS_SEMIBOLD)
            .style(palette::text::default),
    );
    for description in descriptions {
        column = column.push(description_text(description, false));
    }
    if let Some(notice) = notice {
        column = column.push(description_text(notice, true));
    }
    column.push(content).width(Fill).into()
}

fn description_text<'a>(content: &str, italic: bool) -> Element<'a, Message> {
    let line = text(content.to_owned())
        .size(DESCRIPTION_SIZE)
        .line_height(LineHeight::Absolute(Pixels(DESCRIPTION_LINE)))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    if italic {
        line.font(FONT_SANS_ITALIC).into()
    } else {
        line.into()
    }
}

/// One option of a `RadioGroup`: the indicator, the name (coloured as the original's
/// `colorizeLabel`) and the helper text; `on_pick` is `None` when it is disabled.
fn option<'a>(
    name: &str,
    helper: &str,
    color: Option<Color>,
    checked: bool,
    on_pick: Option<Message>,
) -> Element<'a, Message> {
    let enabled = on_pick.is_some();
    let fade = move |color: Color| {
        if enabled {
            color
        } else {
            Color {
                a: color.a * DISABLED_ALPHA,
                ..color
            }
        }
    };
    let label = text(name.to_owned())
        .size(LABEL_SIZE)
        .line_height(LineHeight::Relative(1.4))
        .font(FONT_SANS_MEDIUM)
        .style(move |theme: &Theme| text::Style {
            color: Some(fade(match color {
                Some(color) if enabled => color,
                _ if enabled => theme.colors().text_primary,
                _ => theme.colors().text_secondary,
            })),
        });
    let helper = text(helper.to_owned())
        .size(HELPER_SIZE)
        .line_height(LineHeight::Relative(1.4))
        .style(move |theme: &Theme| text::Style {
            color: Some(fade(theme.colors().text_secondary)),
        });
    let content = row![
        container(indicator(checked, enabled)).padding(Padding {
            top: INDICATOR_TOP,
            ..Padding::ZERO
        }),
        column![label, helper].spacing(STACK_GAP).width(Fill),
    ]
    .spacing(OPTION_GAP)
    .padding([OPTION_PADDING, 0.0]);
    button(content)
        .padding(0)
        .width(Fill)
        .on_press_maybe(on_pick)
        .style(|_: &Theme, _| button::Style::default())
        .into()
}

/// `.radioIndicator`: the outlined circle, filled with the brand colour and its dot when
/// checked.
fn indicator<'a>(checked: bool, enabled: bool) -> Element<'a, Message> {
    let alpha = if enabled { 1.0 } else { DISABLED_ALPHA };
    let dot: Element<'a, Message> = if checked {
        container(space())
            .width(DOT)
            .height(DOT)
            .style(move |theme: &Theme| container::Style {
                background: Some(
                    Color {
                        a: alpha,
                        ..theme.colors().brand_primary_fill
                    }
                    .into(),
                ),
                border: border::rounded(DOT / 2.0),
                ..container::Style::default()
            })
            .into()
    } else {
        space().into()
    };
    container(dot)
        .center(INDICATOR)
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            // `--radio-indicator-border: color-mix(--border-color 70%, #fff 30%)`, and the
            // light theme's darker rings (`RadioGroup.module.css:16-21`).
            let light = palette::is_light(theme);
            let ring = if light {
                palette::checkbox_border_light(theme)
            } else {
                palette::mix(colors.border_color, Color::WHITE, 30.0)
            };
            let (fill, stroke) = if checked && light {
                (
                    colors.brand_primary,
                    palette::radio_selected_border_light(theme),
                )
            } else if checked {
                (colors.brand_primary, colors.brand_primary_foreground)
            } else {
                (palette::mix(colors.background_primary, ring, 45.0), ring)
            };
            container::Style {
                background: Some(Color { a: alpha, ..fill }.into()),
                border: border::rounded(INDICATOR / 2.0)
                    .width(1)
                    .color(Color { a: alpha, ..stroke }),
                ..container::Style::default()
            }
        })
        .into()
}

/// The gap between the "Name banners" switches.
const SECTION_SWITCH_GAP: f32 = 16.0;

/// A "Name banners" switch ("Show members' own banners", "Show flag banners"): the switch
/// with its `label`, then its `description` as plain text; off for edits while the
/// connection is not live.
fn name_banners<'a>(
    label: &'static str,
    description: &'static str,
    on: bool,
    live: bool,
    toggle: fn(bool) -> Message,
) -> Element<'a, Message> {
    let mut switch = toggler(on).size(20).style(palette::toggler::default);
    if live {
        switch = switch.on_toggle(toggle);
    }
    let line = row![
        text(label)
            .size(crate::widgets::form::BODY_SIZE)
            .line_height(Pixels(crate::widgets::form::BODY_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .width(Fill),
        switch,
    ]
    .spacing(12)
    .align_y(iced::Center);
    // Off while not live, saying why (as the 2FA switch beside it).
    let line: Element<'a, Message> = if live {
        line.into()
    } else {
        tooltip_for(
            line,
            NAME_BANNERS_NOT_LIVE,
            iced::widget::tooltip::Position::Top,
        )
        .into()
    };
    column![line, description_text(description, false)]
        .spacing(STACK_GAP)
        .into()
}

/// The 2FA switch: the form `Switch` with its label, disabled with the store's reason as
/// its tooltip.
fn two_factor<'a>(on: bool, disabled: Option<&'static str>) -> Element<'a, Message> {
    let mut switch = toggler(on).size(20).style(palette::toggler::default);
    if disabled.is_none() {
        switch = switch.on_toggle(Message::RequireTwoFactor);
    }
    let line = row![
        text(REQUIRE_TWO_FACTOR)
            .size(crate::widgets::form::BODY_SIZE)
            .line_height(Pixels(crate::widgets::form::BODY_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .width(Fill),
        switch,
    ]
    .spacing(12)
    .align_y(iced::Center);
    match disabled {
        Some(reason) => tooltip_for(line, reason, iced::widget::tooltip::Position::Top).into(),
        None => line.into(),
    }
}
