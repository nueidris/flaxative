//! The invite modal of a channel (Daily use spec §3.6;
//! `fork:fluxer_app/src/features/invite/components/modals/InviteModal.{tsx,module.css}`,
//! `app/components/dialogs/shared/{RecipientList,CopyLinkSection,SelectorModalStyles}.*`),
//! opened by "Invite people" of a channel menu and "Invite members" of a guild menu
//! (`InviteAction::Create`).
//!
//! ```text
//! | Invite friends to Forked                          x |   .root.small
//! | Recipients will be taken to # general               |
//! | [ (q) Search friends                             ]  |
//! | (o) ada            Direct message         [Invite]  |   RecipientList
//! | (o) Weekend plans  Group DM               [ Sent ]  |
//! | (o) grace          grace                  [Invite]  |
//! | Or send an invite link to a friend:                 |   CopyLinkSection
//! | [https://fluxer.forked.io/invite/Xk3mQ9aB  [Copy]]  |
//! | Your invite link expires in 7 days. Edit invite link|
//!
//! | Invite link settings                              x |
//! | Expire after          [7 days               v]      |
//! | Max number of uses    [No limit             v]      |
//! | Temporary membership                        (o  )   |
//! | Members are removed when offline unless given a role.
//! |                         [Cancel] [Create new link]  |
//! ```
//!
//! The store creates the default invite as the modal opens, sends the link to the friends,
//! copies it, and creates a new one with "Create new link"
//! ([`flaxative_core::invites::invite_modal`]); which view shows, the search text, the settings
//! being edited and the copy button's "Copied" are this view's ([`State`]). "Copied" goes
//! back to "Copy" 3 s after the copy, as the original's (#604), or when the link changes or
//! the modal closes; its clock starts with the next snapshot ([`State::sync_clock`]). The list is as high as eight rows (the original's modal is 45 rem high,
//! more than the 720 px window has room for with its footer).

use flaxative_core::Avatar;
use flaxative_core::invites::{
    CreateInviteModal, InviteModalView, InviteRecipient, InviteSettingsModel, RecipientKind,
    custom_max_age, custom_max_uses, invite_modal,
};
use flaxative_core::media_urls::user_avatar;
use flaxative_core::selectors::members::status_of;
use flaxative_core::selectors::sidebar::{DmAvatar, dm_row, row_icon};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, InviteAction, InviteSettings, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, button, column, container, row, scrollable, space, svg, text, toggler};
use iced::{Center, Fill, Length, Padding, Pixels, border};

use super::super::dms;
use super::super::media::{self, Animate};
use crate::Element;
use crate::screens::settings::Choice;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::text_input::{field, input};
use crate::widgets::{avatar, button as buttons, modal};

/// `COPY_DESCRIPTOR`, `COPIED_DESCRIPTOR`.
pub const COPY: &str = "Copy";
pub const COPIED: &str = "Copied";
/// `LINK_HIDDEN_WHILE_SHARING_DESCRIPTOR` (`invite/components/modals/InviteModal.tsx:
/// 149-152`): the link's place while streaming privacy masks invite links.
pub const LINK_HIDDEN: &str = "Link hidden while sharing";
/// `INVITE_LINK_HIDDEN_LABEL_DESCRIPTOR` (`InviteModal.tsx:153-156`): the label over it.
pub const LINK_HIDDEN_LABEL: &str = "Invite link is hidden while sharing:";

/// `.root.small { width: 27.5rem }`.
const WIDTH: f32 = modal::SMALL;
/// `.layout { padding: 1rem }`; the header's title.
const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 18.0;
const TITLE_LINE: f32 = 20.0;
/// `.subtitle`: 0.875 rem, with the 16 px channel icon.
const SUBTITLE_SIZE: f32 = 14.0;
const SUBTITLE_LINE: f32 = 20.0;
const CHANNEL_ICON: f32 = 16.0;
/// `.headerSearch { margin-top: var(--spacing-3) }`, `.headerSearchInput { height: 2.75rem }`.
const SEARCH_GAP: f32 = 12.0;
const SEARCH_ICON: f32 = 20.0;
/// The list: eight rows of `.friendItem` (48 px).
const LIST_HEIGHT: f32 = 384.0;
/// `.friendList { gap: 0.0625rem; padding: var(--spacing-2) 0 }`.
const LIST_GAP: f32 = 1.0;
const LIST_PADDING: f32 = 8.0;
/// `.friendItem { gap: var(--spacing-3); padding: var(--spacing-2) 1rem }`, its hover tint
/// inset by `--spacing-2`.
const ROW_GAP: f32 = 12.0;
const ROW_INSET: f32 = 8.0;
const ROW_PADDING: Padding = Padding {
    top: 8.0,
    right: 8.0,
    bottom: 8.0,
    left: 8.0,
};
const ROW_AVATAR: f32 = 32.0;
/// `.friendName { font-size: 0.875rem; font-weight: 500 }`, `.friendSecondary { font-size:
/// 0.75rem }`.
const NAME_SIZE: f32 = 14.0;
const SECONDARY_SIZE: f32 = 12.0;
/// `.noResults { min-height: 6rem; font-size: 1rem; font-weight: 500 }`.
const EMPTY_SIZE: f32 = 16.0;
/// `Button small`: 2 rem high; `compact` (the copy button): 1.75 rem.
const SMALL_BUTTON: f32 = 32.0;
const COMPACT_BUTTON: f32 = 28.0;
/// `.linkFooter { gap: var(--spacing-2) }`, `.linkSectionLabel { font-size: 0.875rem;
/// font-weight: 500 }`, `.expirationText`, `.editLink { font-size: 0.75rem }`.
const FOOTER_GAP: f32 = 8.0;
const LINK_LABEL_SIZE: f32 = 14.0;
const EXPIRY_SIZE: f32 = 12.0;
/// `.detailedView { gap: var(--spacing-4) }`.
const SETTINGS_GAP: f32 = 16.0;
/// `.warningContainer { gap: var(--spacing-2); padding: var(--spacing-3) }`, its icon 20 px.
const WARNING_GAP: f32 = 8.0;
const WARNING_PADDING: f32 = 12.0;
const WARNING_ICON: f32 = 20.0;

/// Which of the modal's views shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Friends,
    /// "Invite link settings".
    Settings,
}

/// The settings being edited: `InviteModalContent`'s `maxAge`, `maxUses`, `temporary` and
/// whether each list is on "Custom…".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Form {
    pub settings: InviteSettings,
    pub custom_age: bool,
    pub custom_uses: bool,
}

/// The view's half of the invite modal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub view: View,
    /// "Search friends".
    pub query: String,
    /// The settings view's values, from "Edit invite link" until "Create new link" or
    /// "Cancel".
    pub form: Option<Form>,
    /// The link last copied: the copy button says "Copied" while it is the one shown.
    pub copied: Option<String>,
    /// When "Copied" started showing (Unix seconds), from the snapshot after the copy.
    copied_at: Option<i64>,
}

/// How long "Copied" shows (`InviteModal.tsx`: 3 s).
const COPIED_SECONDS: i64 = 3;

impl State {
    /// Takes in the clock at a snapshot (or at [`State::copied_until`]): a new "Copied"
    /// starts its 3 s, and one whose time is over goes back to "Copy" (#604).
    pub fn sync_clock(&mut self, now_unix: i64) {
        match self.copied_at {
            _ if self.copied.is_none() => self.copied_at = None,
            None => self.copied_at = Some(now_unix),
            Some(at) if now_unix - at >= COPIED_SECONDS => {
                self.copied = None;
                self.copied_at = None;
            }
            Some(_) => {}
        }
    }

    /// When "Copied" goes back to "Copy", once its clock runs.
    #[must_use]
    pub fn copied_until(&self) -> Option<i64> {
        self.copied
            .as_ref()
            .and(self.copied_at)
            .map(|at| at + COPIED_SECONDS)
    }
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Search(String),
    /// "Invite" next to a friend or a group: the link goes there.
    Send(Snowflake),
    /// The copy button.
    Copy,
    /// "Edit invite link".
    EditLink,
    /// "Cancel" of the settings: back to the friends.
    Cancel,
    /// An entry of "Expire after", by index; the last is "Custom…".
    Expire(usize),
    /// "Custom expiration (seconds)".
    CustomExpire(String),
    /// An entry of "Max number of uses", by index.
    MaxUses(usize),
    /// "Custom max uses".
    CustomMaxUses(String),
    /// "Temporary membership".
    Temporary(bool),
    /// "Create new link".
    CreateLink,
    /// The X, a click beside the card, Escape.
    Close,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq)]
pub struct InviteView {
    /// "Invite friends to {guildName}", "Invite link settings" or the unavailable modal's.
    pub title: String,
    pub body: Body,
}

/// The view that shows.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "a view model built once per frame for one modal"
)]
pub enum Body {
    /// `InviteModalUnavailable`.
    Unavailable(String),
    Friends(FriendsView),
    Settings(SettingsView),
}

/// The friends to send the link to and the link.
#[derive(Clone, Debug, PartialEq)]
pub struct FriendsView {
    pub modal: Box<InviteModalView>,
    /// The rows the search lists.
    pub recipients: Vec<InviteRecipient>,
    /// Shown instead of the list when it is empty: "No friends match that." for a search,
    /// else "No friends or direct messages yet.".
    pub empty: Option<String>,
    pub link: Option<String>,
    /// "Copy", or "Copied" for the link just copied.
    pub copy: String,
    pub expiry_text: String,
    /// Streaming privacy masks invite links (Settings plan Task 22): the link reads
    /// [`LINK_HIDDEN`] under [`LINK_HIDDEN_LABEL`] and "Copy" is disabled.
    pub masked: bool,
}

/// "Invite link settings".
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsView {
    pub model: InviteSettingsModel,
    pub expire: Vec<Choice<usize>>,
    pub expire_selected: usize,
    /// The custom input's text, while "Custom…" is chosen.
    pub custom_age: Option<String>,
    pub max_uses: Vec<Choice<usize>>,
    pub max_uses_selected: usize,
    pub custom_uses: Option<String>,
    pub temporary: bool,
}

/// The modal the store has open, as `state` shows it.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<InviteView> {
    let modal = invite_modal(app).modal?;
    let view = match modal {
        CreateInviteModal::Unavailable { title, text } => {
            return Some(InviteView {
                title,
                body: Body::Unavailable(text),
            });
        }
        CreateInviteModal::Open(view) => view,
    };
    if let (View::Settings, Some(form)) = (state.view, state.form) {
        return Some(InviteView {
            title: view.settings.title.clone(),
            body: Body::Settings(settings_view(&view.settings, form)),
        });
    }
    let recipients: Vec<InviteRecipient> = view
        .recipients
        .iter()
        .filter(|row| row.matches(&state.query))
        .cloned()
        .collect();
    let empty = recipients.is_empty().then(|| {
        if state.query.trim().is_empty() {
            view.empty_text.clone()
        } else {
            view.no_match_text.clone()
        }
    });
    let copied = view.link.is_some() && state.copied == view.link;
    Some(InviteView {
        title: view.title.clone(),
        body: Body::Friends(FriendsView {
            recipients,
            empty,
            link: view.link.clone(),
            copy: if copied { COPIED } else { COPY }.to_owned(),
            expiry_text: view.expiry_text.clone(),
            masked: flaxative_core::settings::streamer::masks(app).invite_links,
            modal: view,
        }),
    })
}

fn settings_view(model: &InviteSettingsModel, form: Form) -> SettingsView {
    let choices = |options: &[flaxative_core::invites::InviteOption]| -> Vec<Choice<usize>> {
        options
            .iter()
            .enumerate()
            .map(|(index, option)| Choice::new(index, option.label.clone()))
            .collect()
    };
    let selected = |options: &[flaxative_core::invites::InviteOption], custom: bool, value: u32| {
        let custom_index = options.iter().position(|option| option.value.is_none());
        let index = if custom {
            custom_index
        } else {
            options
                .iter()
                .position(|option| option.value == Some(value))
                .or(custom_index)
        };
        index.unwrap_or(0)
    };
    SettingsView {
        expire: choices(&model.expire_options),
        expire_selected: selected(
            &model.expire_options,
            form.custom_age,
            form.settings.max_age,
        ),
        custom_age: form.custom_age.then(|| form.settings.max_age.to_string()),
        max_uses: choices(&model.max_uses_options),
        max_uses_selected: selected(
            &model.max_uses_options,
            form.custom_uses,
            form.settings.max_uses,
        ),
        custom_uses: form.custom_uses.then(|| form.settings.max_uses.to_string()),
        temporary: form.settings.temporary,
        model: model.clone(),
    }
}

/// Starts afresh when `actions` (what a menu told the store) open the modal.
pub fn open_on(state: &mut State, actions: &[UserAction]) {
    if actions
        .iter()
        .any(|action| matches!(action, UserAction::Invite(InviteAction::Create { .. })))
    {
        *state = State::default();
    }
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(CreateInviteModal::Open(view)) = invite_modal(app).modal else {
        if message == Message::Close {
            *state = State::default();
            return vec![UserAction::Invite(InviteAction::Close)];
        }
        return Vec::new();
    };
    let edit = |state: &mut State, change: &dyn Fn(&mut Form)| {
        if let Some(form) = state.form.as_mut() {
            change(form);
        }
        Vec::new()
    };
    match message {
        Message::Search(query) => {
            state.query = query;
            Vec::new()
        }
        Message::Send(id) => vec![UserAction::Invite(InviteAction::SendToFriend {
            user_id: id,
        })],
        // "Copy" is disabled while invite links are masked (`copyDisabled={hideInviteLinks}`).
        Message::Copy if flaxative_core::settings::streamer::masks(app).invite_links => Vec::new(),
        Message::Copy => match &view.link {
            Some(link) => {
                state.copied = Some(link.clone());
                state.copied_at = None;
                vec![UserAction::Invite(InviteAction::Copy)]
            }
            None => Vec::new(),
        },
        Message::EditLink => {
            let settings = &view.settings;
            state.form = Some(Form {
                settings: settings.current,
                custom_age: settings.expire_selected.is_none(),
                custom_uses: settings.max_uses_selected.is_none(),
            });
            state.view = View::Settings;
            Vec::new()
        }
        Message::Cancel => {
            state.view = View::Friends;
            state.form = None;
            Vec::new()
        }
        Message::Expire(index) => {
            let option = view.settings.expire_options.get(index).map(|o| o.value);
            edit(state, &|form| match option {
                Some(Some(value)) => {
                    form.custom_age = false;
                    form.settings.max_age = value;
                }
                Some(None) => form.custom_age = true,
                None => {}
            })
        }
        Message::CustomExpire(raw) => {
            let value = custom_max_age(&raw);
            edit(state, &|form| form.settings.max_age = value)
        }
        Message::MaxUses(index) => {
            let option = view.settings.max_uses_options.get(index).map(|o| o.value);
            edit(state, &|form| match option {
                Some(Some(value)) => {
                    form.custom_uses = false;
                    form.settings.max_uses = value;
                }
                Some(None) => form.custom_uses = true,
                None => {}
            })
        }
        Message::CustomMaxUses(raw) => {
            let value = custom_max_uses(&raw);
            edit(state, &|form| form.settings.max_uses = value)
        }
        Message::Temporary(on) => edit(state, &|form| form.settings.temporary = on),
        Message::CreateLink => {
            let Some(form) = state.form.take() else {
                return Vec::new();
            };
            state.view = View::Friends;
            vec![UserAction::Invite(InviteAction::Configure(form.settings))]
        }
        Message::Close => {
            *state = State::default();
            vec![UserAction::Invite(InviteAction::Close)]
        }
    }
}

/// The avatars of the rows, to request while the modal is open.
#[must_use]
pub fn avatars(app: &App, state: &State) -> Vec<Avatar> {
    let Some(InviteView {
        body: Body::Friends(friends),
        ..
    }) = model(app, state)
    else {
        return Vec::new();
    };
    friends
        .recipients
        .iter()
        .flat_map(|row| match row_avatar(app, row) {
            RowAvatar::User(avatar) => vec![avatar],
            RowAvatar::Dm(_, DmAvatar::User(avatar)) => vec![avatar],
            RowAvatar::Dm(_, DmAvatar::GroupIcon(icon)) => vec![Avatar::Remote(icon)],
            RowAvatar::Dm(_, DmAvatar::Cluster(members)) => members,
        })
        .collect()
}

/// A row's picture: a group's as the DM list draws it, else the user's avatar.
enum RowAvatar {
    User(Avatar),
    Dm(Snowflake, DmAvatar),
}

fn row_avatar(app: &App, row: &InviteRecipient) -> RowAvatar {
    if row.kind == RecipientKind::GroupDm
        && let Some(dm) = row.channel_id.and_then(|channel| dm_row(app, channel))
    {
        return RowAvatar::Dm(dm.channel_id, dm.avatar);
    }
    let avatar = match (app.session.endpoints.as_ref(), app.users.get(row.user_id)) {
        (Some(endpoints), Some(user)) => user_avatar(endpoints, user, 32),
        _ => Avatar::Default(flaxative_core::media_urls::default_avatar_index(
            row.user_id,
        )),
    };
    RowAvatar::User(avatar)
}

/// `base` with the modal of `view` over it; its messages go through `wrap`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    view: &InviteView,
    state: &'a State,
    app: &'a App,
    media: &'a media::State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, card(view, state, app, media).map(wrap), close)
}

/// The card of `view`.
pub fn card<'a>(
    view: &InviteView,
    state: &'a State,
    app: &'a App,
    media: &'a media::State,
) -> Element<'a, Message> {
    match &view.body {
        Body::Unavailable(text) => modal::card(
            &view.title,
            Some(Message::Close),
            modal::description(text.clone()),
            Vec::new(),
            WIDTH,
        ),
        Body::Settings(settings) => modal::card(
            &view.title,
            Some(Message::Close),
            settings_content(settings),
            vec![
                buttons::secondary(&settings.model.cancel)
                    .on_press(Message::Cancel)
                    .into(),
                buttons::primary(&settings.model.create)
                    .width(Length::Shrink)
                    .on_press(Message::CreateLink)
                    .into(),
            ],
            WIDTH,
        ),
        Body::Friends(friends) => friends_card(&view.title, friends, state, app, media),
    }
}

fn friends_card<'a>(
    title: &str,
    friends: &FriendsView,
    state: &'a State,
    app: &'a App,
    media: &'a media::State,
) -> Element<'a, Message> {
    let view = &friends.modal;
    let title = text(title.to_owned())
        .size(TITLE_SIZE)
        .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
        .font(FONT_SANS_SEMIBOLD)
        .width(Fill);
    let close = button(svg(icons::svg(IconName::X)).width(24).height(24).style(
        |theme: &Theme, status| svg::Style {
            color: Some(match status {
                svg::Status::Hovered => theme.colors().text_primary,
                svg::Status::Idle => theme.colors().text_primary_muted.scale_alpha(0.5),
            }),
        },
    ))
    .padding(4)
    .style(|_: &Theme, _| button::Style::default())
    .on_press(Message::Close);
    let channel_icon = app
        .channels
        .by_id
        .get(&view.channel_id)
        .map_or(IconName::Hash, |channel| {
            icons::for_channel(row_icon(app, channel))
        });
    let subtitle = row![
        text(view.subtitle.clone())
            .size(SUBTITLE_SIZE)
            .line_height(LineHeight::Absolute(Pixels(SUBTITLE_LINE)))
            .style(palette::text::muted)
            .wrapping(Wrapping::None),
        svg(icons::svg(channel_icon))
            .width(CHANNEL_ICON)
            .height(CHANNEL_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_secondary),
            }),
        container(
            // The name's emoji as images (#655).
            crate::widgets::emoji_text::name(
                &view.channel_name,
                media::name_images(app, media).as_ref(),
            )
            .size(SUBTITLE_SIZE)
            .line_height(SUBTITLE_LINE)
            .font(FONT_SANS_MEDIUM),
        )
        .width(Fill)
        .clip(true),
    ]
    .spacing(4)
    .align_y(Center);
    let warning = view.paused_warning.clone().map(|warning| {
        container(
            row![
                svg(icons::svg(IconName::WarningCircle))
                    .width(WARNING_ICON)
                    .height(WARNING_ICON)
                    .style(|theme: &Theme, _| svg::Style {
                        color: Some(theme.colors().status_idle),
                    }),
                text(warning).size(14).width(Fill),
            ]
            .spacing(WARNING_GAP),
        )
        .padding(WARNING_PADDING)
        .style(|theme: &Theme| {
            let idle = theme.colors().status_idle;
            container::Style {
                background: Some(idle.scale_alpha(0.1).into()),
                border: border::rounded(theme.tokens().radii.md)
                    .width(1.0)
                    .color(idle.scale_alpha(0.3)),
                ..container::Style::default()
            }
        })
    });
    let search = container(
        row![
            svg(icons::svg(IconName::MagnifyingGlass))
                .width(SEARCH_ICON)
                .height(SEARCH_ICON)
                .style(palette::svg::icon_muted),
            input(&view.search_placeholder, &state.query)
                .on_input(Message::Search)
                .width(Fill),
        ]
        .spacing(8)
        .align_y(Center),
    )
    .padding(Padding {
        top: SEARCH_GAP,
        ..Padding::ZERO
    });
    let header = column![row![title, close].align_y(Center), subtitle]
        .push(warning)
        .push(search)
        .spacing(8);

    let list: Element<'a, Message> = if view.loading {
        container(
            svg(icons::svg(IconName::CircleNotch))
                .width(32)
                .height(32)
                .style(palette::svg::icon_muted),
        )
        .center_x(Fill)
        .center_y(LIST_HEIGHT)
        .into()
    } else if let Some(empty) = &friends.empty {
        container(
            text(empty.clone())
                .size(EMPTY_SIZE)
                .font(FONT_SANS_MEDIUM)
                .style(palette::text::muted),
        )
        .center_x(Fill)
        .center_y(LIST_HEIGHT)
        .into()
    } else {
        scrollable(
            friends
                .recipients
                .iter()
                .fold(Column::new().spacing(LIST_GAP), |list, recipient| {
                    list.push(recipient_row(app, recipient, media))
                })
                .padding(Padding::from([LIST_PADDING, 0.0])),
        )
        .height(LIST_HEIGHT)
        .into()
    };

    let has_link = friends.link.is_some();
    let copy = buttons::primary(&friends.copy)
        .width(Length::Shrink)
        .height(COMPACT_BUTTON)
        .padding([0, 12])
        .on_press_maybe((has_link && !friends.masked).then_some(Message::Copy));
    let shown_link = match &friends.link {
        Some(_) if friends.masked => LINK_HIDDEN.to_owned(),
        Some(link) => link.clone(),
        None => view.link_placeholder.clone(),
    };
    let link = container(
        row![
            container(text(shown_link).size(14).wrapping(Wrapping::None).style(
                move |theme: &Theme| text::Style {
                    color: Some(if has_link {
                        theme.colors().text_primary
                    } else {
                        theme.colors().text_tertiary
                    }),
                }
            ),)
            .width(Fill)
            .clip(true),
            copy,
        ]
        .spacing(8)
        .align_y(Center),
    )
    .padding(Padding {
        top: 6.0,
        right: 6.0,
        bottom: 6.0,
        left: 16.0,
    })
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: border::rounded(theme.tokens().radii.md)
            .width(1.0)
            .color(theme.colors().background_modifier_accent),
        ..container::Style::default()
    });
    let expiry = row![
        text(friends.expiry_text.clone())
            .size(EXPIRY_SIZE)
            .line_height(LineHeight::Relative(1.4))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        button(
            text(view.edit_link.clone())
                .size(EXPIRY_SIZE)
                .line_height(LineHeight::Relative(1.4)),
        )
        .padding(0)
        .style(|theme: &Theme, status| button::Style {
            background: None,
            text_color: theme.colors().text_link.scale_alpha(
                if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    0.8
                } else {
                    1.0
                },
            ),
            ..button::Style::default()
        })
        .on_press(Message::EditLink),
    ]
    .spacing(4)
    .align_y(Center);
    let footer = column![
        text(if friends.masked {
            LINK_HIDDEN_LABEL.to_owned()
        } else {
            view.link_label.clone()
        })
        .size(LINK_LABEL_SIZE)
        .font(FONT_SANS_MEDIUM),
        link,
        expiry,
    ]
    .spacing(FOOTER_GAP);

    container(
        column![
            container(header).padding(PADDING),
            list,
            container(footer).padding(PADDING),
        ]
        .width(Fill),
    )
    .width(WIDTH)
    .style(modal::card_style)
    .on_glass(Part::Modal, modal::RADIUS)
}

/// A row of `RecipientList`: the picture, the name over "Direct message", "Group DM" or the
/// username, and the small "Invite" (a disabled "Sent" once sent).
fn recipient_row<'a>(
    app: &App,
    recipient: &InviteRecipient,
    media: &media::State,
) -> Element<'a, Message> {
    let backdrop = crate::theme::view_color(|colors| colors.background_secondary);
    let picture: Element<'a, Message> = match row_avatar(app, recipient) {
        RowAvatar::User(picture) => avatar::view_on(
            media.avatar(&picture, Animate::No),
            ROW_AVATAR,
            Some(status_of(app, recipient.user_id)),
            backdrop,
        ),
        RowAvatar::Dm(channel_id, picture) => dms::picture(
            channel_id,
            &picture,
            None,
            ROW_AVATAR,
            backdrop,
            media,
            Animate::No,
        ),
    };
    let info = column![
        text(recipient.name.clone())
            .size(NAME_SIZE)
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None),
        text(recipient.secondary.clone())
            .size(SECONDARY_SIZE)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    ];
    let invite = buttons::secondary(&recipient.button.label)
        .width(Length::Shrink)
        .height(SMALL_BUTTON)
        .padding([0, 12])
        .on_press_maybe(
            (recipient.button.enabled && !recipient.sending).then_some(Message::Send(recipient.id)),
        );
    let content = row![picture, container(info).width(Fill).clip(true), invite,]
        .spacing(ROW_GAP)
        .align_y(Center);
    container(
        container(content)
            .padding(ROW_PADDING)
            .width(Fill)
            .style(|_: &Theme| container::Style::default()),
    )
    .padding(Padding {
        left: ROW_INSET,
        right: ROW_INSET,
        ..Padding::ZERO
    })
    .into()
}

/// "Invite link settings": the two lists with their custom inputs, and the switch.
fn settings_content<'a>(settings: &SettingsView) -> Element<'a, Message> {
    let model = &settings.model;
    let list =
        |label: &str, choices: &[Choice<usize>], selected: usize, on_pick: fn(usize) -> Message| {
            let current = choices.get(selected).cloned();
            column![
                text(label.to_owned())
                    .size(14)
                    .line_height(LineHeight::Absolute(Pixels(20.0)))
                    .font(FONT_SANS_MEDIUM),
                iced::widget::pick_list(choices.to_vec(), current, move |choice: Choice<usize>| {
                    on_pick(choice.value)
                })
                .text_size(14)
                .padding([10, 16])
                .width(Fill),
            ]
            .spacing(6)
        };
    let hint = |hint: &str| {
        text(hint.to_owned())
            .size(12)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
    };
    let mut content = column![list(
        &model.expire_label,
        &settings.expire,
        settings.expire_selected,
        Message::Expire,
    )]
    .spacing(SETTINGS_GAP);
    if let Some(value) = &settings.custom_age {
        content = content.push(
            column![
                field(
                    &model.custom_expiry_label,
                    input("", value).on_input(Message::CustomExpire),
                    None,
                ),
                hint(&model.custom_expiry_hint),
            ]
            .spacing(6),
        );
    }
    content = content.push(list(
        &model.max_uses_label,
        &settings.max_uses,
        settings.max_uses_selected,
        Message::MaxUses,
    ));
    if let Some(value) = &settings.custom_uses {
        content = content.push(
            column![
                field(
                    &model.custom_max_uses_label,
                    input("", value).on_input(Message::CustomMaxUses),
                    None,
                ),
                hint(&model.custom_max_uses_hint),
            ]
            .spacing(6),
        );
    }
    content = content.push(
        row![
            column![
                text(model.temporary_label.clone())
                    .size(14)
                    .line_height(LineHeight::Absolute(Pixels(20.0)))
                    .font(FONT_SANS_MEDIUM),
                text(model.temporary_hint.clone())
                    .size(14)
                    .line_height(LineHeight::Absolute(Pixels(20.0)))
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary_muted),
                    }),
            ]
            .spacing(4)
            .width(Fill),
            toggler(settings.temporary)
                .size(22)
                .on_toggle(Message::Temporary),
        ]
        .spacing(16)
        .align_y(Center),
    );
    content.push(space().height(0)).into()
}
