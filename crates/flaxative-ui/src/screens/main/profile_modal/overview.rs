//! The full profile's "Overview" tab (`ProfileContent.tsx:35-69`, `.profileContent`,
//! `.profileContentHeader`): every voice call, the whole bio, the local time, the membership,
//! the roles, the connections as cards and the note.

use flaxative_core::App;
use flaxative_core::selectors::profile::ProfileModalModel;
use flaxative_core::theme_css::Part;
use iced::widget::text::LineHeight;
use iced::widget::text_editor as editor;
use iced::widget::{Column, column, container, mouse_area, text};
use iced::{Fill, Padding, Pixels, border};

use super::{Message, NOTE_ID, State, popout_message};
use crate::Element;
use crate::screens::main::media;
use crate::screens::main::profile_popout;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::widgets::panel::boxed;

/// `.profileContent { padding: 1rem; padding-top: 0 }`, `.profileContentHeader { gap: 0.75rem }`
/// (scaled by `--profile-modal-scale`).
const PADDING: f32 = 16.0;
const GAP: f32 = 12.0;
/// `.noteTextareaBase { padding: 0.25rem; font-size: 0.875rem; line-height: 1rem;
/// border-radius: 0.375rem }`; `NOTE_MIN_ROWS`..`NOTE_MAX_ROWS` lines.
const NOTE_SIZE: f32 = 14.0;
const NOTE_LINE: f32 = 16.0;
const NOTE_PADDING: f32 = 4.0;
const NOTE_RADIUS: f32 = 6.0;
const NOTE_MAX_LINES: f32 = 8.0;

/// The tab, `scale` being the modal's (`--profile-modal-scale`).
pub fn view<'a>(
    model: &ProfileModalModel,
    state: &'a State,
    app: &'a App,
    media: &media::State,
    scale: f32,
) -> Element<'a, Message> {
    let overview = &model.overview;
    let mut sections: Vec<Element<'a, Message>> = Vec::new();
    // `showAllActivities`: a card per call.
    let streaming = flaxative_core::selectors::is_streaming(app, model.user_id);
    // The "Playing" card before the voice cards (Game activity spec §9.1).
    if let Some(card) = profile_popout::activity_card(app, model.user_id) {
        sections.push(profile_popout::activity_card_view(&card, media).map(popout_message));
    }
    if !overview.voice_activity.is_empty() {
        sections.push(
            Column::with_children(overview.voice_activity.iter().map(|activity| {
                profile_popout::voice_card(activity, streaming).map(popout_message)
            }))
            .spacing(8)
            .into(),
        );
    }
    if let Some(bio) = &model.header.bio {
        let bio = profile_popout::bio_view(
            bio,
            app,
            Some(media),
            None,
            state.bio_revealed(model.header.user_id),
        );
        sections.push(boxed(Part::ProfileBio, bio.map(popout_message)));
    }
    if let Some(time) = &overview.local_time {
        sections.push(profile_popout::local_time(time).map(popout_message));
    }
    sections.push(profile_popout::member_since(&overview.member_since, media).map(popout_message));
    // Also without roles for whoever may manage them (`UserProfileRoles`, #217).
    if !overview.roles.is_empty() || overview.can_manage_roles || overview.can_self_assign_roles {
        let manage = model
            .header
            .guild_id
            .filter(|_| overview.can_manage_roles)
            .map(|guild_id| (guild_id, model.header.user_id));
        let self_assignable = model
            .header
            .guild_id
            .filter(|_| overview.can_self_assign_roles)
            .map(|guild_id| (guild_id, model.header.user_id));
        sections.push(
            profile_popout::roles(&overview.roles, manage, self_assignable).map(popout_message),
        );
    }
    // `UserProfileConnections` draws nothing while streaming privacy hides personal
    // information (`UserProfileShared.tsx:515-517`; #1244).
    let masked = flaxative_core::settings::streamer::masks(app).personal_information;
    if !overview.connections.is_empty() && !masked {
        sections.push(
            container(profile_popout::connection_cards(&overview.connections).map(popout_message))
                .padding(Padding {
                    top: 12.0,
                    ..Padding::ZERO
                })
                .into(),
        );
    }
    // `UserNoteEditor` draws nothing while streaming privacy hides personal information
    // (`UserNoteEditor.tsx:73-75`; Settings plan Task 22).
    if !masked {
        sections.push(note(model, state));
    }
    container(Column::with_children(sections).spacing(GAP * scale))
        .padding(Padding {
            top: 0.0,
            right: PADDING * scale,
            bottom: PADDING * scale,
            left: PADDING * scale,
        })
        .width(Fill)
        .into()
}

/// `UserNoteEditor`: "Note" over the note, edited in place.
fn note<'a>(model: &ProfileModalModel, state: &'a State) -> Element<'a, Message> {
    let overview = &model.overview;
    let title = text(overview.note_title)
        .size(14.0)
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let field: Element<'a, Message> = match state
        .note
        .as_ref()
        .filter(|draft| draft.user_id == model.user_id)
    {
        // `.noteTextareaEditing`: a border and `--background-secondary`.
        Some(draft) => editor(&draft.content)
            .id(NOTE_ID)
            .on_action(Message::Note)
            .size(NOTE_SIZE)
            .line_height(LineHeight::Absolute(Pixels(NOTE_LINE)))
            .padding(NOTE_PADDING)
            .max_height(NOTE_LINE * NOTE_MAX_LINES + 2.0 * NOTE_PADDING)
            .style(|theme: &Theme, _| {
                let colors = theme.colors();
                editor::Style {
                    background: colors.background_secondary.into(),
                    border: border::rounded(NOTE_RADIUS)
                        .width(1.0)
                        .color(colors.background_header_secondary),
                    placeholder: colors.text_tertiary,
                    value: colors.text_primary,
                    selection: colors.text_selection,
                }
            })
            .into(),
        // `.noteTextareaNotEditing`: the note, or "Click to add a note".
        None => {
            let empty = overview.note.is_empty();
            let shown = if empty {
                overview.note_placeholder.to_owned()
            } else {
                overview.note.clone()
            };
            let body = container(
                text(shown)
                    .size(NOTE_SIZE)
                    .line_height(Pixels(NOTE_LINE))
                    .style(move |theme: &Theme| text::Style {
                        color: Some(if empty {
                            theme.colors().text_tertiary
                        } else {
                            theme.colors().text_primary
                        }),
                    }),
            )
            .width(Fill)
            .padding(NOTE_PADDING + 1.0);
            mouse_area(body)
                .on_press(Message::EditNote)
                .interaction(iced::mouse::Interaction::Text)
                .into()
        }
    };
    // A press on the note is not the modal's blur.
    let field = iced::widget::opaque(field);
    column![title, field].spacing(4).into()
}
