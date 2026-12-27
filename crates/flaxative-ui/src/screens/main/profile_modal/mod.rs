//! The full profile modal (Daily use 38, spec §3.10, #216): what the web app's
//! `UserProfileModal` shows (`fork:fluxer_app/src/features/user/components/modals/UserProfileModal.{tsx,module.css}`,
//! `user_profile_modal/{ProfileMediaHeader,UserProfileModalUserInfo,ProfileBody,ProfileContent,UserNoteEditor}.tsx`).
//! The model is `flaxative_core::selectors::profile::profile_modal`; this module draws it and
//! says what its clicks ask of the store. [`overview`] draws the "Overview" tab, [`mutuals`]
//! the mutual friends and places.
//!
//! ```text
//! +----------------------------------------+  min(40rem, 100vw - 3rem, 76.923vh - 2.3rem)
//! | banner (20:7, accent / image)          |  wide, 10:13; a 4 px accent border
//! |  (avatar 120)          [Message]       |  the avatar over the banner's lower edge
//! | name BOT                               |
//! | username [badges]                      |
//! | pronouns, custom status                |
//! | Overview | Mutual friends | Mutual ... |  tabs (none on one's own profile)
//! | +------------------------------------+ |
//! | | the tab, scrolled                  | |
//! | +------------------------------------+ |
//! +----------------------------------------+
//! ```
//!
//! The note is edited in place: a click on it edits it (and takes the keyboard focus), a
//! click anywhere else in the modal, a tab, a row or closing it is the blur, which saves the
//! note when it changed (`UserNoteEditor.tsx` `handleBlur`; the store skips an unchanged
//! note); whatever else closes the modal saves it first ([`State::save_before_closing`]).
//! "Add note" opens it with the note edited and focused once the note is known
//! ([`State::sync`], #629). The header has the relationship button and "More", whose menu
//! (`flaxative_core::menus::profile_more`) opens over the modal (#629). Left out: "Report user
//! profile", the avatar and banner menus, the global/community profile switch, and the
//! right-click menus of the mutual rows.

pub mod mutuals;
pub mod overview;

use flaxative_core::menus::RelationshipButtonKind;
use flaxative_core::selectors::profile::{ProfileAction, ProfileModalModel, ProfilePopout};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, ProfileTab, SettingsTab, UserAction};
use fluxer_proto::{Snowflake, UserStatus};
use iced::widget::text::Wrapping;
use iced::widget::text_editor::{self, Content};
use iced::widget::{
    Column, Space, column, container, mouse_area, opaque, responsive, row, scrollable, space,
    stack, svg, text,
};
use iced::{Border, Center, Color, Fill, Length, Padding, Pixels, Size, border};
use url::Url;

use super::media::{self, Animate};
use super::profile_popout::{self, rgb};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::skin::{surface, view_border};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::inline_flow::measure_text;
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::{avatar, modal};

/// The note editor's widget id, for the keyboard focus.
pub const NOTE_ID: &str = "profile-note";

/// `.modalRoot { width: min(40rem, calc(100vw - 3rem), calc(76.923svh - 2.307688rem)) }`.
const MAX_WIDTH: f32 = 640.0;
const WINDOW_MARGIN: f32 = 48.0;
const HEIGHT_FACTOR: f32 = 0.769_23;
const HEIGHT_MARGIN: f32 = 36.923;
/// `aspect-ratio: 10 / 13`.
const ASPECT: f32 = 1.3;
/// `--profile-modal-radius: 0.5rem; --profile-modal-border-width: 0.25rem`.
const RADIUS: f32 = 8.0;
const BORDER: f32 = 4.0;
/// `PROFILE_MODAL_GEOMETRY`: the banner's 600 × 210 view box, the 120 px avatar 16 px from the
/// start, its 4.8 px border (`getStatusGeometry(120)`); every length scales with the banner.
const VIEW_BOX_WIDTH: f32 = 600.0;
const BANNER_RATIO: f32 = 7.0 / 20.0;
const AVATAR: f32 = 120.0;
const AVATAR_RING: f32 = 4.8;
const AVATAR_LEFT: f32 = 16.0;
/// `.headerContainer { min-height: 2.375rem; padding: 1rem 1rem 0 }` (scaled).
const HEADER_MIN: f32 = 38.0;
const HEADER_PADDING: f32 = 16.0;
/// `.contentContainer { margin: 1rem; gap: 0.75rem }` (scaled).
const CONTENT_MARGIN: f32 = 16.0;
const CONTENT_GAP: f32 = 12.0;
/// `.userInfo { padding-inline-start: 0.75rem }`; `.userInfoContent { gap: 0.25rem }`.
const INFO_START: f32 = 12.0;
const INFO_GAP: f32 = 4.0;
/// `.userName { font-size: 1.5rem; font-weight: 600; line-height: 1.25 }`.
const NAME_SIZE: f32 = 24.0;
/// `.usernameRow`, `.pronouns { font-size: 0.875rem; line-height: 1.125rem }`.
const TAG_SIZE: f32 = 14.0;
const TAG_LINE: f32 = 18.0;
/// `.tab { padding: 0.5rem 1rem; font-size: 0.875rem; font-weight: 500;
/// border-bottom: 0.125rem }` (`Tabs.module.css`); `.tabsWrapper { margin-bottom: 0.5rem }`.
const TAB_PADDING: Padding = Padding {
    top: 8.0,
    right: 16.0,
    bottom: 8.0,
    left: 16.0,
};
const TAB_SIZE: f32 = 14.0;
const TAB_UNDERLINE: f32 = 2.0;
const TABS_BELOW: f32 = 8.0;
/// `.profileContentWrapper { border-radius: 0.5rem }`.
const CONTENT_RADIUS: f32 = 8.0;
/// `.button.small { height: 2.125rem }`.
const BUTTON_HEIGHT: f32 = 34.0;

/// The note being edited, and the focus it asks for.
#[derive(Debug, Default)]
pub struct State {
    /// Shift alone is held: a click on a user mentions them instead of opening their popout
    /// (`PreloadableUserPopout.tsx:83-90`); kept here, set from the modifiers.
    pub shift_only: bool,
    note: Option<NoteDraft>,
    focus: bool,
    /// The modal "Add note" opened whose note was given the keyboard (#629), so it is given
    /// once per opening.
    note_focused: Option<Snowflake>,
    /// The spoilers of a bio revealed by a click (#218), by spoiler index, with the user
    /// whose bio it is: the popout and the full profile of that user share them; another
    /// user's bio starts hidden.
    bio_spoilers: Option<(Snowflake, std::collections::BTreeSet<usize>)>,
}

/// No spoiler revealed.
static NO_SPOILERS: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();

#[derive(Debug)]
struct NoteDraft {
    user_id: Snowflake,
    content: Content,
}

impl Clone for State {
    fn clone(&self) -> Self {
        Self {
            shift_only: self.shift_only,
            note: self.note.as_ref().map(|draft| NoteDraft {
                user_id: draft.user_id,
                content: Content::with_text(&draft.content.text()),
            }),
            focus: self.focus,
            note_focused: self.note_focused,
            bio_spoilers: self.bio_spoilers.clone(),
        }
    }
}

impl State {
    /// The spoilers of `user_id`'s bio that were revealed (#218).
    #[must_use]
    pub fn bio_revealed(&self, user_id: Snowflake) -> &std::collections::BTreeSet<usize> {
        match &self.bio_spoilers {
            Some((user, revealed)) if *user == user_id => revealed,
            _ => &NO_SPOILERS,
        }
    }

    /// A click on spoiler `index` of `user_id`'s bio: revealed, or hidden again.
    pub fn toggle_bio_spoiler(&mut self, user_id: Snowflake, index: usize) {
        if self
            .bio_spoilers
            .as_ref()
            .is_none_or(|(user, _)| *user != user_id)
        {
            self.bio_spoilers = Some((user_id, std::collections::BTreeSet::new()));
        }
        if let Some((_, revealed)) = &mut self.bio_spoilers
            && !revealed.remove(&index)
        {
            revealed.insert(index);
        }
    }

    /// Whether the note on `user_id` is being edited.
    #[must_use]
    pub fn editing(&self, user_id: Snowflake) -> bool {
        self.note
            .as_ref()
            .is_some_and(|draft| draft.user_id == user_id)
    }

    /// The widget to focus, once: the note editor after a click on the note.
    pub fn take_focus(&mut self) -> Option<&'static str> {
        std::mem::take(&mut self.focus).then_some(NOTE_ID)
    }

    /// Follows the store: a modal "Add note" opened edits its note, once the note is known,
    /// and gives it the keyboard (`autoFocusNote`, #629). The widget to focus, once.
    pub fn sync(&mut self, app: &App) -> Option<&'static str> {
        let Some(open) = app.profiles.modal.filter(|open| open.focus_note) else {
            self.note_focused = None;
            return None;
        };
        if self.note_focused == Some(open.user_id) || app.profiles.note_loading(open.user_id) {
            return None;
        }
        self.note_focused = Some(open.user_id);
        if !self.editing(open.user_id) {
            self.start_editing(open.user_id, app);
        }
        Some(NOTE_ID)
    }

    /// The note on `user_id` as the store has it, edited from its end.
    fn start_editing(&mut self, user_id: Snowflake, app: &App) {
        let note = app
            .profiles
            .notes
            .get(&user_id)
            .cloned()
            .unwrap_or_default();
        let mut content = Content::with_text(&note);
        content.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
        self.note = Some(NoteDraft { user_id, content });
    }

    /// When `actions` close the modal or show someone else in it (`MessageUser`,
    /// `OpenSettings`, `CloseProfileModal`, `OpenProfileModal` of another user), the note
    /// being edited is saved first, so it does not come back half-edited.
    pub fn save_before_closing(&mut self, actions: &mut Vec<UserAction>) {
        let Some(draft) = &self.note else {
            return;
        };
        let editing = draft.user_id;
        let closes = actions.iter().any(|action| match action {
            UserAction::MessageUser { .. }
            | UserAction::OpenSettings(_)
            | UserAction::CloseProfileModal => true,
            UserAction::OpenProfileModal { user_id, .. } | UserAction::AddNote { user_id } => {
                *user_id != editing
            }
            _ => false,
        });
        if closes && let Some(save) = self.blur() {
            actions.insert(0, save);
        }
    }

    /// The blur: the note typed, to save; editing ends.
    fn blur(&mut self) -> Option<UserAction> {
        let draft = self.note.take()?;
        Some(UserAction::SaveNote {
            user_id: draft.user_id,
            note: draft.content.text().replace("\r\n", "\n"),
        })
    }
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The backdrop, Escape or a mutual row that leaves it.
    Close,
    /// A tab.
    Tab(ProfileTab),
    /// "Message".
    Message(Snowflake),
    /// "Edit profile" (one's own).
    EditProfile,
    /// A click on the note while it is not edited.
    EditNote,
    /// Typing in the note.
    Note(text_editor::Action),
    /// A click in the modal outside the note.
    Blur,
    /// A mutual friend: their profile in place of this one.
    MutualFriend(Snowflake),
    /// A mutual community: go to it.
    Guild(Snowflake),
    /// A mutual group: open it.
    Group(Snowflake),
    /// A link of the bio, a badge or a connection.
    Link(String),
    /// A voice activity card: go to the call.
    Voice {
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
    },
    /// Nothing for the store.
    Nothing,
    /// A spoiler of the bio was clicked: revealed or hidden again (#218).
    Spoiler(usize),
    /// The community tag chip beside the name (#1530): its tag card (`main::update` takes it
    /// before it gets here).
    OpenTagCard {
        guild_id: Snowflake,
        bounds: iced::Rectangle,
    },
    /// The roles section's "Add role" (#217; `main::update` takes it before it gets here).
    AddRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        bounds: iced::Rectangle,
    },
    /// A pill's "Remove role {name}" (#217).
    RemoveRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
    /// The relationship button of the user's profile (#629;
    /// [`flaxative_core::menus::relationship_button`]).
    Relationship(Snowflake),
    /// The "More" button (#629): its menu, under `bounds` (`main::update` takes it before
    /// it gets here).
    More {
        user_id: Snowflake,
        bounds: iced::Rectangle,
    },
}

/// Where the voice activity card goes (`VoiceActivityCard.tsx` `handleGuildNavigate`,
/// `handleDMNavigate`, both `selectChannel`): the voice channel in its community (opened,
/// not joined), or the DM of a call.
#[must_use]
pub fn go_to_voice(guild_id: Option<Snowflake>, channel_id: Snowflake) -> Vec<UserAction> {
    vec![
        UserAction::SelectGuild(guild_id),
        UserAction::SelectChannel(channel_id),
    ]
}

/// A pill's "Remove role {name}" (`GuildMemberCommands.removeRole`, #217): the member
/// action that toggles the role off.
#[must_use]
pub fn remove_role(guild_id: Snowflake, user_id: Snowflake, role_id: Snowflake) -> UserAction {
    UserAction::Admin(flaxative_core::admin::AdminAction::Member(
        flaxative_core::admin::MemberAction::ToggleRole {
            guild_id,
            user_id,
            role_id,
        },
    ))
}

/// What `message` asks of the store.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(open) = app.profiles.modal else {
        state.note = None;
        return Vec::new();
    };
    match message {
        Message::Spoiler(index) => {
            state.toggle_bio_spoiler(open.user_id, index);
            Vec::new()
        }
        Message::EditNote => {
            if !state.editing(open.user_id) {
                state.start_editing(open.user_id, app);
                state.focus = true;
            }
            Vec::new()
        }
        Message::Note(action) => {
            if let Some(draft) = state
                .note
                .as_mut()
                .filter(|draft| draft.user_id == open.user_id)
            {
                // `maxLength={256}`: typing stops at the limit.
                let full = draft.content.text().chars().count()
                    >= flaxative_core::profiles::NOTE_MAX_LENGTH;
                if !(full && action.is_edit() && !is_deletion(&action)) {
                    draft.content.perform(action);
                }
            }
            Vec::new()
        }
        message => {
            let mut actions: Vec<UserAction> = state.blur().into_iter().collect();
            actions.extend(match message {
                Message::Close => vec![UserAction::CloseProfileModal],
                Message::Tab(tab) => vec![UserAction::OpenProfileModal {
                    user_id: open.user_id,
                    guild_id: open.guild_id,
                    tab,
                }],
                Message::Message(user_id) => vec![UserAction::MessageUser {
                    user_id,
                    confirmed: false,
                }],
                Message::EditProfile => {
                    vec![UserAction::OpenSettings(Some(SettingsTab::MyProfile))]
                }
                // `handleMutualFriendClick`: the friend's profile replaces this one.
                Message::MutualFriend(user_id) => vec![UserAction::OpenProfileModal {
                    user_id,
                    guild_id: open.guild_id,
                    tab: ProfileTab::Overview,
                }],
                Message::Guild(guild) => vec![
                    UserAction::CloseProfileModal,
                    UserAction::SelectGuild(Some(guild)),
                ],
                Message::Group(channel) => vec![
                    UserAction::CloseProfileModal,
                    UserAction::SelectGuild(None),
                    UserAction::SelectChannel(channel),
                ],
                // Server data: a link that is not a URL is not opened.
                Message::Link(url) => {
                    if Url::parse(&url).is_ok() {
                        vec![UserAction::OpenExternal { url }]
                    } else {
                        Vec::new()
                    }
                }
                Message::Voice {
                    guild_id,
                    channel_id,
                } => {
                    let mut go = vec![UserAction::CloseProfileModal];
                    go.extend(go_to_voice(guild_id, channel_id));
                    go
                }
                Message::RemoveRole {
                    guild_id,
                    user_id,
                    role_id,
                } => vec![remove_role(guild_id, user_id, role_id)],
                Message::Relationship(user_id) => {
                    flaxative_core::menus::relationship_button(app, user_id)
                        .map(|button| button.action)
                        .into_iter()
                        .collect()
                }
                Message::Blur
                | Message::Nothing
                | Message::EditNote
                | Message::Note(_)
                | Message::Spoiler(_)
                | Message::OpenTagCard { .. }
                | Message::AddRole { .. }
                | Message::More { .. } => Vec::new(),
            });
            actions
        }
    }
}

/// Whether `action` removes text.
fn is_deletion(action: &text_editor::Action) -> bool {
    matches!(
        action,
        text_editor::Action::Edit(text_editor::Edit::Backspace | text_editor::Edit::Delete)
    )
}

/// The tabs as drawn, `(label, selected)`; none on one's own profile, which has a line
/// instead (`ProfileBody.tsx`).
#[must_use]
pub fn tabs(model: &ProfileModalModel) -> Vec<(String, bool)> {
    if model.header.is_self {
        return Vec::new();
    }
    model
        .tabs
        .iter()
        .map(|item| (item.label.clone(), item.tab == model.tab))
        .collect()
}

/// The images the open modal shows: the avatar, the banner, the badges, the custom status
/// emoji, the membership's community icon, the mutual friends' avatars and the mutual
/// communities' icons. Their still URLs, then the animated ones that play.
#[must_use]
pub fn wanted(app: &App, local: &crate::app::Local) -> (Vec<Url>, Vec<Url>) {
    let mut still = Vec::new();
    let mut animated = Vec::new();
    let Some(model) = flaxative_core::selectors::profile::profile_modal(app) else {
        return (still, animated);
    };
    let mut add = |image: &flaxative_core::media_urls::MediaImage, animate: bool| {
        still.push(image.still.clone());
        if let Some(url) = image.animated.as_ref().filter(|_| animate) {
            animated.push(url.clone());
        }
    };
    let header = &model.header;
    if let flaxative_core::Avatar::Remote(image) = &header.avatar {
        add(image, true);
    }
    // The bio's emoji (#295).
    let bio_emoji = header
        .bio
        .as_deref()
        .map(|bio| super::profile_popout::bio_emoji_urls(app, bio))
        .unwrap_or_default();
    if let Some(banner) = &header.banner {
        add(
            banner,
            media::profile_banner_animates(app, &local.media).on(),
        );
    }
    if let flaxative_core::selectors::profile::MemberSince::Guild {
        guild_icon: Some(icon),
        ..
    } = &header.member_since
    {
        add(icon, false);
    }
    if model.tab == ProfileTab::MutualFriends {
        for friend in &model.mutual_friends {
            if let flaxative_core::Avatar::Remote(image) = &friend.avatar {
                add(image, false);
            }
        }
    }
    if model.tab == ProfileTab::MutualPlaces {
        for place in &model.mutual_places {
            if let flaxative_core::selectors::profile::MutualPlace::Guild {
                icon: Some(icon), ..
            } = place
            {
                add(icon, false);
            }
        }
    }
    still.extend(badge_urls(header));
    still.extend(super::status_popout::wanted(app, [header.user_id]));
    still.extend(bio_emoji);
    (still, animated)
}

/// The badge images of a profile (the popout's and the modal's).
#[must_use]
pub fn badge_urls(header: &ProfilePopout) -> Vec<Url> {
    header
        .badges
        .iter()
        .filter_map(|badge| badge.image.as_deref())
        .filter_map(|url| Url::parse(url).ok())
        .collect()
}

/// `base` with the modal of `model` over a backdrop; a click on the backdrop and Escape
/// close it. While a profile popout is open over it (one opened from a mutual row), Escape
/// is left to the window's ladder, which closes that popout first (`LayerManager.ts:38-53`:
/// the top layer goes first).
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ProfileModalModel,
    state: &'a State,
    app: &'a App,
    media: &'a media::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    let escape = app.profiles.open.is_none().then(|| close.clone());
    let backdrop = opaque(
        mouse_area(container(space().width(Fill).height(Fill)).style(modal::backdrop_style))
            .on_press(close.clone()),
    );
    let model = model.clone();
    let card_wrap = wrap.clone();
    let card = responsive(move |size| {
        let width = card_width(size);
        container(opaque(
            view(&model, state, app, media, width).map(card_wrap.clone()),
        ))
        .center(Fill)
        .into()
    });
    let layer: Element<'a, M> = stack![backdrop, card].into();
    stack![
        base,
        crate::screens::main::screenshare::picker::on_escape(layer, escape)
    ]
    .into()
}

/// The modal's width in a window of `size`.
#[must_use]
pub fn card_width(size: Size) -> f32 {
    MAX_WIDTH
        .min(size.width - WINDOW_MARGIN)
        .min(size.height * HEIGHT_FACTOR - HEIGHT_MARGIN)
        .max(240.0)
}

/// The modal, `width` wide.
pub fn view<'a>(
    model: &ProfileModalModel,
    state: &'a State,
    app: &'a App,
    media: &media::State,
    width: f32,
) -> Element<'a, Message> {
    let header = &model.header;
    let accent = rgb(header.accent);
    let frame = view_border(Part::ProfileModal, border::rounded(RADIUS).width(BORDER));
    let inner = width - 2.0 * frame.width;
    let scale = inner / VIEW_BOX_WIDTH;

    let mut body = Column::new()
        .spacing(CONTENT_GAP * scale)
        .push(user_info(header, app, media));
    let tabs = tabs(model);
    if tabs.is_empty() {
        body = body.push(
            container(separator())
                .padding(Padding {
                    bottom: TABS_BELOW,
                    ..Padding::ZERO
                })
                .width(Fill),
        );
    } else {
        body = body.push(
            container(tab_bar(model, &tabs))
                .padding(Padding {
                    bottom: TABS_BELOW,
                    ..Padding::ZERO
                })
                .width(Fill),
        );
    }
    let tab: Element<'a, Message> = match model.tab {
        ProfileTab::Overview => overview::view(model, state, app, media, scale),
        ProfileTab::MutualFriends => mutuals::friends(model, media),
        ProfileTab::MutualPlaces => mutuals::places(model, media),
    };
    let content = container(scrollable(tab).width(Fill).height(Fill))
        .width(Fill)
        .height(Fill)
        .clip(true)
        .style(surface(Part::ProfileModalContent, |theme: &Theme| {
            container::Style {
                background: Some(theme.colors().background_primary.into()),
                border: border::rounded(CONTENT_RADIUS),
                ..container::Style::default()
            }
        }));
    body = body.push(content);

    let card = column![
        media_header(model, app, media, accent, frame, width),
        container(body)
            .padding(CONTENT_MARGIN * scale)
            .width(Fill)
            .height(Fill)
    ];
    // A click anywhere in the modal but the note is the note's blur.
    let card = mouse_area(card)
        .on_press(Message::Blur)
        .interaction(iced::mouse::Interaction::Idle);
    container(card)
        .width(width)
        .height(width * ASPECT)
        .padding(frame.width)
        .clip(true)
        .style(surface(Part::ProfileModal, move |theme: &Theme| {
            container::Style {
                background: Some(theme.colors().background_primary.into()),
                border: border::rounded(RADIUS).width(BORDER).color(accent),
                ..container::Style::default()
            }
        }))
        .on_glass(Part::ProfileModal, RADIUS)
}

/// The banner, the avatar over its lower edge and the action buttons under it on the
/// right (`ProfileMediaHeader`), in a modal `width` wide with the line `frame` around it.
fn media_header<'a>(
    model: &ProfileModalModel,
    app: &App,
    media: &media::State,
    accent: Color,
    frame: Border,
    width: f32,
) -> Element<'a, Message> {
    let header = &model.header;
    let inner = width - 2.0 * frame.width;
    let scale = inner / VIEW_BOX_WIDTH;
    let banner_height = inner * BANNER_RATIO;
    let picture = header
        .banner
        .as_ref()
        .and_then(|banner| media.image(banner, Animate::Playing));
    let banner = profile_popout::banner(picture, accent, frame, Size::new(inner, banner_height));
    let buttons = container(action_buttons(header, app))
        .height(HEADER_MIN * scale)
        .align_y(Center);
    let header_row = container(row![space().width(Fill), buttons])
        .padding(Padding {
            top: HEADER_PADDING * scale,
            right: HEADER_PADDING * scale,
            bottom: 0.0,
            left: HEADER_PADDING * scale,
        })
        .width(Fill);

    let size = AVATAR * scale;
    let ring = AVATAR_RING * scale;
    let source = media.avatar(&header.avatar, Animate::Playing);
    let presence = (!matches!(header.status, UserStatus::Offline | UserStatus::Invisible))
        .then(|| header.status.clone());
    let disc = container(avatar::view_part(
        Part::ProfileModalAvatarImage,
        source,
        size,
        presence,
        crate::theme::view_color(|colors| colors.background_primary),
        1.0,
    ))
    .padding(ring)
    .style(surface(Part::ProfileModalAvatar, move |theme: &Theme| {
        let corner = avatar::corner_of(theme, Part::ProfileModalAvatarImage, size);
        container::Style {
            background: Some(theme.colors().background_primary.into()),
            border: border::rounded(corner + ring),
            ..container::Style::default()
        }
    }));
    let avatar_top = banner_height - (AVATAR / 2.0 + AVATAR_RING) * scale;
    let avatar_layer = column![
        space().height(avatar_top),
        row![space().width(AVATAR_LEFT * scale), disc]
    ];
    // A stack takes the size of its first layer: the whole header, the avatar's ring
    // included where it reaches below the buttons' row.
    let total = (banner_height + HEADER_PADDING * scale + HEADER_MIN * scale)
        .max(avatar_top + size + 2.0 * ring);
    stack![
        column![banner, header_row].width(Fill).height(total),
        avatar_layer
    ]
    .width(Fill)
    .height(total)
    .into()
}

/// The header's buttons (`renderActionButtons`, #629): "Message" ("Open DM" for a blocked
/// user), the relationship button and "More" for someone else; "Edit profile" and "More"
/// for oneself.
fn action_buttons<'a>(header: &ProfilePopout, app: &App) -> Element<'a, Message> {
    let user_id = header.user_id;
    let blocked = flaxative_core::social::relationship(app, user_id).is_some_and(|relationship| {
        relationship.r#type == fluxer_proto::models::RelationshipType::Blocked
    });
    let main = match header.action {
        Some(ProfileAction::EditProfile) => Some(primary_button(
            "Edit profile",
            IconName::PencilSimple,
            Message::EditProfile,
        )),
        Some(ProfileAction::Message) => Some(primary_button(
            if blocked { "Open DM" } else { "Message" },
            IconName::ChatTeardrop,
            Message::Message(user_id),
        )),
        None => None,
    };
    let Some(main) = main else {
        return Space::new().into();
    };
    let mut buttons = row![main].spacing(ACTION_GAP).align_y(Center);
    if let Some(button) = flaxative_core::menus::relationship_button(app, user_id) {
        let icon = match button.kind {
            RelationshipButtonKind::RemoveFriend => IconName::UserMinus,
            RelationshipButtonKind::Unblock => IconName::Prohibit,
            RelationshipButtonKind::Accept => IconName::CheckCircle,
            RelationshipButtonKind::Cancel => IconName::ClockCounterClockwise,
            RelationshipButtonKind::SendRequest => IconName::UserPlus,
        };
        let square = iced::widget::button(square_icon(icon))
            .width(BUTTON_HEIGHT)
            .height(BUTTON_HEIGHT)
            .padding(0)
            .on_press(Message::Relationship(user_id))
            .style(crate::theme::palette::button::secondary);
        buttons = buttons.push(crate::widgets::tooltip::tooltip_for(
            square,
            button.label,
            iced::widget::tooltip::Position::Top,
        ));
    }
    buttons.push(more_button(user_id)).into()
}

/// `.actionButtons { gap: 0.5rem }`.
const ACTION_GAP: f32 = 8.0;

/// The small primary button with its icon before the label.
fn primary_button<'a>(
    label: &'static str,
    glyph: IconName,
    message: Message,
) -> Element<'a, Message> {
    let content = row![
        svg(icons::svg(glyph))
            .width(16)
            .height(16)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().button_primary_text),
            }),
        text(label)
            .size(13)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().button_primary_text),
            })
    ]
    .spacing(6)
    .align_y(Center);
    iced::widget::button(container(content).center_y(Fill))
        .height(BUTTON_HEIGHT)
        .padding([6, 10])
        .on_press(message)
        .style(crate::theme::palette::button::primary)
        .into()
}

/// A square secondary button's icon, 16 px in the button's text colour.
fn square_icon<'a>(glyph: IconName) -> Element<'a, Message> {
    container(
        svg(icons::svg(glyph))
            .width(16)
            .height(16)
            .style(|theme: &Theme, status| svg::Style {
                color: Some(
                    crate::theme::palette::button::secondary(
                        theme,
                        match status {
                            svg::Status::Hovered => iced::widget::button::Status::Hovered,
                            svg::Status::Idle => iced::widget::button::Status::Active,
                        },
                    )
                    .text_color,
                ),
            }),
    )
    .center(BUTTON_HEIGHT)
    .into()
}

/// "More" (`DotsThreeIcon` bold, a square secondary button): its menu opens under it, its
/// right edge on the button's (`openFromElementBottomRight`).
fn more_button<'a>(user_id: Snowflake) -> Element<'a, Message> {
    let face = |status: iced::widget::button::Status| -> Element<'a, Message> {
        container(square_icon(IconName::DotsThree))
            .width(BUTTON_HEIGHT)
            .height(BUTTON_HEIGHT)
            .style(move |theme: &Theme| {
                let style = crate::theme::palette::button::secondary(theme, status);
                container::Style {
                    background: style.background,
                    border: style.border,
                    ..container::Style::default()
                }
            })
            .into()
    };
    crate::widgets::popout::trigger(
        iced::widget::hover(
            face(iced::widget::button::Status::Active),
            face(iced::widget::button::Status::Hovered),
        ),
        move |bounds| Message::More { user_id, bounds },
    )
}

/// The notices, the name with the BOT tag, the username with the badges, the pronouns and
/// the custom status (`UserProfileModalUserInfo.tsx`).
fn user_info<'a>(
    header: &ProfilePopout,
    app: &'a App,
    media: &media::State,
) -> Element<'a, Message> {
    let mut info = Column::new().spacing(INFO_GAP);
    for notice in &header.notices {
        info = info.push(profile_popout::alert(notice).map(|_| Message::Nothing));
    }
    let name_text = |shown: String| {
        text(shown)
            .size(NAME_SIZE)
            .line_height(1.25)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
    };
    let bot = header.bot.then(|| {
        container(
            text("BOT")
                .size(12.0)
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_on_brand_primary),
                }),
        )
        .padding([1, 5])
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().brand_primary.into()),
            border: border::rounded(3.0),
            ..container::Style::default()
        })
    });
    // The community tag the user wears (#1530), beside the name, before the BOT tag: the name
    // cut first, then the chip dropped ([`tag_chip::fit`]), in what the BOT tag leaves.
    let name: Element<'a, Message> =
        match profile_popout::profile_chip(app, header.user_id, header.guild_id, media) {
            Some(art) => {
                let bot_width = if header.bot {
                    measure_text("BOT", FONT_SANS_SEMIBOLD, 12.0).ceil() + 2.0 * 5.0 + 6.0
                } else {
                    0.0
                };
                tag_chip::name_line_within(
                    move |room| room - bot_width,
                    header.display_name.clone(),
                    FONT_SANS_SEMIBOLD,
                    NAME_SIZE,
                    NAME_SIZE * 1.25,
                    Some(art),
                    ChipSize::Cozy,
                    |theme: &Theme| theme.colors().background_secondary,
                    |guild_id, bounds| Message::OpenTagCard { guild_id, bounds },
                    move |shown, _| name_text(shown).into(),
                )
            }
            None => container(name_text(header.display_name.clone()))
                .clip(true)
                .into(),
        };
    info = info.push(row![name].push(bot).spacing(6).align_y(Center));
    let tag = text(header.tag.clone())
        .size(TAG_SIZE)
        .line_height(Pixels(TAG_LINE))
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let mut tag_row = row![tag].spacing(6).align_y(Center);
    if !header.badges.is_empty() {
        tag_row =
            tag_row.push(profile_popout::badge_row(&header.badges, media).map(popout_message));
    }
    info = info.push(tag_row);
    if let Some(pronouns) = &header.pronouns {
        info = info.push(
            text(pronouns.clone())
                .size(TAG_SIZE)
                .line_height(Pixels(TAG_LINE))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        );
    }
    if let Some(status) = &header.custom_status {
        info = info.push(super::status_popout::line_view_sized(
            status,
            super::status_popout::images(media, super::status_popout::endpoints(app)),
            12.0,
            16.0,
            crate::theme::fonts::FONT_SANS,
            |theme: &Theme| theme.colors().text_primary_muted,
        ));
    }
    container(info)
        .padding(Padding {
            left: INFO_START,
            ..Padding::ZERO
        })
        .width(Fill)
        .into()
}

/// The popout's own messages as the modal's.
pub(crate) fn popout_message(message: profile_popout::Message) -> Message {
    match message {
        profile_popout::Message::Link(url) => Message::Link(url),
        profile_popout::Message::Spoiler(index) => Message::Spoiler(index),
        profile_popout::Message::AddRole {
            guild_id,
            user_id,
            bounds,
        } => Message::AddRole {
            guild_id,
            user_id,
            bounds,
        },
        profile_popout::Message::RemoveRole {
            guild_id,
            user_id,
            role_id,
        } => Message::RemoveRole {
            guild_id,
            user_id,
            role_id,
        },
        profile_popout::Message::Voice {
            guild_id,
            channel_id,
        } => Message::Voice {
            guild_id,
            channel_id,
        },
        _ => Message::Nothing,
    }
}

/// `Tabs`: the labels on a line, the selected one underlined in `--brand-primary-light`.
fn tab_bar<'a>(model: &ProfileModalModel, tabs: &[(String, bool)]) -> Element<'a, Message> {
    let items = model
        .tabs
        .iter()
        .zip(tabs)
        .map(|(item, (label, selected))| {
            let selected = *selected;
            let label = text(label.clone())
                .size(TAB_SIZE)
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(move |theme: &Theme| text::Style {
                    color: Some(if selected {
                        crate::theme::palette::brand_accent(theme)
                    } else {
                        theme.colors().text_primary_muted
                    }),
                });
            let underline = container(Space::new())
                .width(Fill)
                .height(TAB_UNDERLINE)
                .style(move |theme: &Theme| container::Style {
                    background: selected.then(|| crate::theme::palette::brand_accent(theme).into()),
                    ..container::Style::default()
                });
            let tab =
                column![container(label).padding(TAB_PADDING), underline].width(Length::Shrink);
            mouse_area(tab)
                .on_press(Message::Tab(item.tab))
                .interaction(iced::mouse::Interaction::Pointer)
                .into()
        });
    column![
        iced::widget::Row::with_children(items),
        // The bar's own bottom line, under the selected tab's.
        separator()
    ]
    .width(Fill)
    .into()
}

/// A 1 px `--background-modifier-accent` line.
fn separator<'a>() -> Element<'a, Message> {
    container(Space::new())
        .width(Fill)
        .height(1)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        })
        .into()
}
