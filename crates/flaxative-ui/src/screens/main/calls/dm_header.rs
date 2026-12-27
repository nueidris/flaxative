//! A DM's call: the header's call buttons, voice and video
//! (`fork:fluxer_app/src/features/channel/components/channel_header_components/CallButtons.tsx`)
//! and, while there is a call, the row of who is in it above the chat with its controls
//! (`fork:fluxer_app/src/features/channel/components/channel_view/dm_channel_view/{CallParticipantsRow.tsx,CallControls.tsx,shared.ts}`,
//! `direct_message/DMChannelView.module.css`).
//!
//! ```text
//! +--------------------------------------------+
//! | @ Ada L.                  [phone] [video]  |  header
//! +--------------------------------------------+
//! |            (me)  (ada, dimmed)             |  who is in the call; who is rung, dimmed
//! |            [ control bar  ]                |  in the call: the call's control bar
//! +--------------------------------------------+
//! | messages, composer                         |
//! ```
//!
//! The video call button (Camera spec, inventory row 7) starts or joins the call like the
//! voice one ("Start video call" does not turn the camera on); in the call it turns the
//! camera on or off without the preview, drawn selected while it is on. The original's
//! system DMs, which cannot host calls, do not exist in this client.
//!
//! Not in the call, the row offers "Join call", or Accept and Reject while the call rings
//! for the user. The avatars keep the original's default size (64 px, 12 px apart); the
//! original resizes the row by dragging and scales them with it, which is left out, as are
//! the ring pulse and the participants' context menu.

use flaxative_core::App;
use flaxative_core::selectors::members::display_name;
use flaxative_core::selectors::voice::is_speaking;
use flaxative_core::theme_css::Part;
use fluxer_proto::{ChannelType, Snowflake};
use iced::widget::text::Wrapping;
use iced::widget::{Row, Stack, button, column, container, row, svg, text};
use iced::{Center, Fill, Length, Padding, border};

use super::incoming::{ACCEPT, REJECT};
use super::{Message, call_of, in_call};
use crate::Element;
use crate::screens::main::call::control_bar::{self, ControlBarModel};
use crate::screens::main::call::{self, VOICE_SURFACE_0, VOICE_TEXT_STRONG};
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::avatar;
use crate::widgets::panel::panel;
use crate::widgets::speaking_ring::speaking_ring;

/// The header button's tooltips (`START_VOICE_CALL_DESCRIPTOR`, `JOIN_VOICE_CALL_DESCRIPTOR`,
/// `LEAVE_VOICE_CALL_DESCRIPTOR`).
pub const START_VOICE_CALL: &str = "Start voice call";
pub const JOIN_VOICE_CALL: &str = "Join voice call";
pub const LEAVE_VOICE_CALL: &str = "Leave voice call";
/// The video call button's tooltips (`START_VIDEO_CALL_DESCRIPTOR`,
/// `JOIN_VIDEO_CALL_DESCRIPTOR`); with participants, [`join_video_call_with`].
pub const START_VIDEO_CALL: &str = "Start video call";
pub const JOIN_VIDEO_CALL: &str = "Join video call";
/// `JOIN_CALL_DESCRIPTOR`: the row's button while not in the call.
pub const JOIN_CALL: &str = "Join call";

/// `CALL_AVATAR_DEFAULT_SIZE` and the default gap.
pub const AVATAR: f32 = 64.0;
const GAP: f32 = 12.0;
/// `.callParticipantsRow { min-height: 6rem }`, `.callBannerBody { padding: 0.75rem 1rem }`.
const ROW_MIN_HEIGHT: f32 = 96.0;
const BODY_PADDING: Padding = Padding {
    top: 12.0,
    right: 16.0,
    bottom: 12.0,
    left: 16.0,
};
/// `.callControlBarSection { padding: 0 1rem 0.875rem }`; `.callControls { gap: 0.75rem }`.
const CONTROLS_BOTTOM: f32 = 14.0;
const CONTROLS_GAP: f32 = 12.0;
/// `.callParticipantRinging .callParticipantAvatar { filter: brightness(0.55) }`: a black
/// veil of 45 %.
const RINGING_VEIL: f32 = 0.45;
/// A button of the row: the `Button` component's medium size.
const BUTTON_HEIGHT: f32 = 40.0;
const BUTTON_ICON: f32 = 16.0;

/// A call button of the header.
#[derive(Clone, Debug, PartialEq)]
pub struct CallButtonModel {
    /// `PhoneIcon` or `VideoCameraIcon`.
    pub icon: IconName,
    pub label: String,
    /// Drawn on (`isSelected`): the user is in this DM's call; for the video button, the
    /// camera is on in it.
    pub in_call: bool,
    pub message: Message,
}

/// "Join video call (# participant)" / "(# participants)" (`CallButtons.tsx:145-151`).
#[must_use]
pub fn join_video_call_with(participants: usize) -> String {
    if participants == 1 {
        format!("{JOIN_VIDEO_CALL} (1 participant)")
    } else {
        format!("{JOIN_VIDEO_CALL} ({participants} participants)")
    }
}

/// One avatar of the row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallParticipantModel {
    pub user_id: Snowflake,
    pub name: String,
    /// The user's avatar (`CallParticipantsRow.tsx:177-186`); it plays while they speak.
    pub avatar: flaxative_core::Avatar,
    /// Being rung and not in the call yet: dimmed.
    pub ringing: bool,
    pub speaking: bool,
}

/// The row above a DM's chat while it has a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRowModel {
    pub channel_id: Snowflake,
    /// The user first, then who is in the call, then who is rung.
    pub participants: Vec<CallParticipantModel>,
    /// Existing watchable/active screen shares, only in the selected joined call.
    pub streams: Vec<call::stream_tile::StreamTileModel>,
    /// In the call: its control bar.
    pub controls: Option<ControlBarModel>,
    /// Not in the call and it rings for the user: Accept and Reject instead of "Join call".
    pub incoming: bool,
}

/// The selected channel, when it is a DM or a group DM (the personal notes cannot call).
fn selected_dm(app: &App) -> Option<Snowflake> {
    app.ui
        .selected_channel
        .and_then(|id| app.channels.by_id.get(&id))
        .filter(|channel| matches!(channel.r#type, ChannelType::Dm | ChannelType::GroupDm))
        .map(|channel| channel.id)
}

/// Who is in the DM's call: as the gateway announced the call, and as the voice states say.
fn in_the_call(app: &App, channel_id: Snowflake) -> Vec<Snowflake> {
    let mut users: Vec<Snowflake> = call_of(app, channel_id)
        .map(|call| {
            call.voice_states
                .iter()
                .map(|state| state.user_id)
                .collect()
        })
        .unwrap_or_default();
    for state in app.voice.states.in_channel(channel_id) {
        if !users.contains(&state.user_id) {
            users.push(state.user_id);
        }
    }
    users
}

/// Whether the call of the DM `channel_id` can be joined from its call message's "Join the
/// call" (`CallMessage.tsx` `shouldShowJoinLink`, `useCallHeaderState`): the call goes on,
/// with someone in it or rung, and this device is neither in it nor on its way there, nor rung
/// by it.
#[must_use]
pub fn joinable(app: &App, channel_id: Snowflake) -> bool {
    flaxative_core::chat::system_text::call_joinable(app, channel_id)
}

/// The call button of the selected DM's header; `None` outside DMs.
#[must_use]
pub fn button_model(app: &App) -> Option<CallButtonModel> {
    let channel_id = selected_dm(app)?;
    let (label, in_call, message) = if in_call(app, channel_id) {
        (LEAVE_VOICE_CALL, true, Message::HangUp(channel_id))
    } else if !in_the_call(app, channel_id).is_empty() {
        (JOIN_VOICE_CALL, false, Message::Accept(channel_id))
    } else {
        (START_VOICE_CALL, false, Message::Start(channel_id))
    };
    Some(CallButtonModel {
        icon: IconName::Phone,
        label: label.to_owned(),
        in_call,
        message,
    })
}

/// The video call button of the selected DM's header; `None` outside DMs
/// (`VideoCallButton`): in the call, "Turn on camera" / "Turn off camera" (no preview);
/// a call with people in it, "Join video call (n participants)"; a call nobody is in yet,
/// "Join video call"; no call, "Start video call".
#[must_use]
pub fn video_button_model(app: &App) -> Option<CallButtonModel> {
    use flaxative_core::voice::camera::limits::{TURN_OFF_CAMERA, TURN_ON_CAMERA};
    let channel_id = selected_dm(app)?;
    let camera_on = app.voice.camera.is_on();
    let (label, in_call, message) = if in_call(app, channel_id) {
        let label = if camera_on {
            TURN_OFF_CAMERA
        } else {
            TURN_ON_CAMERA
        };
        (label.to_owned(), camera_on, Message::ToggleCamera)
    } else {
        let participants = in_the_call(app, channel_id).len();
        if participants > 0 {
            (
                join_video_call_with(participants),
                false,
                Message::Accept(channel_id),
            )
        } else if call_of(app, channel_id).is_some() {
            (
                JOIN_VIDEO_CALL.to_owned(),
                false,
                Message::Accept(channel_id),
            )
        } else {
            (
                START_VIDEO_CALL.to_owned(),
                false,
                Message::Start(channel_id),
            )
        }
    };
    Some(CallButtonModel {
        icon: IconName::VideoCamera,
        label,
        in_call,
        message,
    })
}

/// The call buttons of the selected DM's header, voice then video; empty outside DMs.
#[must_use]
pub fn buttons(app: &App) -> Vec<CallButtonModel> {
    button_model(app)
        .into_iter()
        .chain(video_button_model(app))
        .collect()
}

/// The row of the selected DM's call; `None` outside DMs and while nobody is in the call or
/// rung.
#[must_use]
pub fn row_model(app: &App) -> Option<CallRowModel> {
    let channel_id = selected_dm(app)?;
    let call = call_of(app, channel_id);
    let joined = in_the_call(app, channel_id);
    let ringing: &[Snowflake] = call.map_or(&[], |call| call.ringing.as_slice());
    let me = app.session.user().map(|user| user.id);
    let recipients: Vec<Snowflake> = app
        .channels
        .by_id
        .get(&channel_id)
        .map(|channel| channel.recipients.iter().map(|user| user.id).collect())
        .unwrap_or_default();

    // `CallParticipantsRow`: the user, who is in the call, the recipients, who is rung;
    // each once, and only when in the call or rung.
    let order = me
        .into_iter()
        .chain(joined.iter().copied())
        .chain(recipients)
        .chain(ringing.iter().copied());
    let mut participants: Vec<CallParticipantModel> = Vec::new();
    for user_id in order {
        if participants.iter().any(|shown| shown.user_id == user_id) {
            continue;
        }
        let there = joined.contains(&user_id);
        let rung = !there && ringing.contains(&user_id);
        if !there && !rung {
            continue;
        }
        participants.push(CallParticipantModel {
            user_id,
            name: display_name(app, user_id, None),
            avatar: crate::screens::main::media::user_avatar(app, user_id, None),
            ringing: rung,
            speaking: there && is_speaking(app, user_id),
        });
    }
    if participants.is_empty() {
        return None;
    }
    let here = in_call(app, channel_id);
    Some(CallRowModel {
        channel_id,
        participants,
        streams: if here { call::stream_tile::model(app, channel_id) } else { Vec::new() },
        // The DM shape of "More options" ("Show my own camera", "Show non-video
        // participants"; `MoreOptions::dm`): the button is there too (#998).
        controls: here.then(|| control_bar::ControlBarModel {
            grid_view: Some(
                app.machine.voice.settings.video.call_layout
                    == flaxative_core::voice::CallLayout::Grid,
            ),
            ..control_bar::model(app)
        }),
        incoming: !here && app.voice.calls.incoming == Some(channel_id),
    })
}

/// The row: the avatars, and under them the controls.
pub fn row_view<'a>(
    model: &CallRowModel,
    media: &'a crate::screens::main::media::State,
) -> Element<'a, Message> {
    let avatars = Row::with_children(
        model
            .participants
            .iter()
            .map(|participant| participant_view(participant, media)),
    )
    .spacing(GAP)
    .align_y(Center);
    let body = container(avatars)
        .center_x(Fill)
        .center_y(Length::Shrink)
        .height(Length::Shrink)
        .padding(BODY_PADDING);
    let body = container(body).center_y(ROW_MIN_HEIGHT + BODY_PADDING.top + BODY_PADDING.bottom);

    let channel_id = model.channel_id;
    let controls: Element<'a, Message> = match &model.controls {
        Some(controls) => controls_view(channel_id, controls),
        None if model.incoming => row![
            row_button(
                ACCEPT,
                IconName::Phone,
                Message::Accept(channel_id),
                palette::button::secondary
            ),
            row_button(
                REJECT,
                IconName::X,
                Message::Decline(channel_id),
                palette::button::danger
            ),
        ]
        .spacing(CONTROLS_GAP)
        .into(),
        None => row_button(
            JOIN_CALL,
            IconName::Phone,
            Message::Accept(channel_id),
            palette::button::secondary,
        ),
    };
    let controls = container(controls).center_x(Fill).padding(Padding {
        bottom: CONTROLS_BOTTOM,
        ..Padding::ZERO
    });

    panel(
        Part::CallBanner,
        call::surface,
        column![]
            .push(call::compact::stream_stage(&model.streams, media).map(|stage| stage.map(Message::Controls)))
            .push(body)
            .push(controls)
            .width(Fill),
    )
}

/// The call's control bar for the DM's call: its disconnect button hangs up.
pub fn controls_view<'a>(
    channel_id: Snowflake,
    controls: &ControlBarModel,
) -> Element<'a, Message> {
    control_bar::view(controls).map(move |message| match message {
        call::Message::Disconnect => Message::HangUp(channel_id),
        other => Message::Controls(other),
    })
}

/// One avatar: with the speaking ring, and dimmed while the user is being rung.
pub fn participant_view<'a, M: 'a>(
    participant: &CallParticipantModel,
    media: &crate::screens::main::media::State,
) -> Element<'a, M> {
    let face = avatar::view_on::<M>(
        media.avatar(
            &participant.avatar,
            crate::screens::main::media::Animate::playing_if(participant.speaking),
        ),
        AVATAR,
        None,
        VOICE_SURFACE_0,
    );
    let face: Element<'a, M> = if participant.ringing {
        Stack::new()
            .width(AVATAR)
            .height(AVATAR)
            .push(face)
            .push(
                container(iced::widget::Space::new())
                    .width(AVATAR)
                    .height(AVATAR)
                    .style(|_theme: &Theme| container::Style {
                        background: Some(palette::scrim(RINGING_VEIL).into()),
                        border: border::rounded(AVATAR / 2.0),
                        ..container::Style::default()
                    }),
            )
            .into()
    } else {
        face
    };
    speaking_ring(face, AVATAR, participant.speaking)
}

/// A button of the row with a glyph before its label.
fn row_button<'a>(
    label: &'static str,
    icon: IconName,
    message: Message,
    style: fn(&Theme, button::Status) -> button::Style,
) -> Element<'a, Message> {
    let content = row![
        svg(icons::svg(icon))
            .width(BUTTON_ICON)
            .height(BUTTON_ICON)
            .style(|_theme: &Theme, _| svg::Style {
                color: Some(VOICE_TEXT_STRONG),
            }),
        text(label)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
    ]
    .spacing(8)
    .align_y(Center);
    button(container(content).center_y(Fill))
        .height(BUTTON_HEIGHT)
        .padding(Padding {
            left: 16.0,
            right: 16.0,
            ..Padding::ZERO
        })
        .on_press(message)
        .style(style)
        .into()
}
