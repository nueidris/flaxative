//! Settings → Notifications (Desktop shell plan, Task 39; spec §9, §3 rows 56–60), drawn from
//! `flaxative_core::shell::notif_prefs::notifications_page`
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/notifications_tab/`):
//!
//! - General (`Notifications.tsx`, `PushSettings.tsx`): "Enable desktop notifications" (the
//!   machine-local switch, [`super::Message::NotificationsToggled`]), "Enable unread message
//!   badge" and "Push notification inactive timeout", a dropdown of 1 to 10 minutes.
//! - Mention preference (`MentionPreferenceTab.tsx`): the five radios.
//! - Sounds (`NotificationsTabSounds.tsx`): the "Master volume" card (0–200 %, its reset
//!   button while it is off the default), "Disable all notification sounds", then the list of
//!   the sounds the client plays, a switch, a "Preview sound" link and a volume slider each,
//!   with a reset button for a sound that has its own volume; the common ones
//!   first, the others behind "Show more sound effects", which is the screen's own state
//!   ([`super::State::notification_sounds_expanded`]). While every sound is off the slider,
//!   the switches and the previews are disabled, and what they send is ignored.

use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::local::{LocalChange, Narration};
use flaxative_core::settings::queue::PrefsChange;
use flaxative_core::shell::notif_prefs::{
    self, GeneralSection, MASTER_VOLUME_DEFAULT, MASTER_VOLUME_MAX, MentionPreference,
    MentionSection, NotificationSound, PrefSwitch, SoundPackOverride, SoundRow, SoundsSection,
};
use flaxative_core::shell::{NotificationPrefsAction, ShellAction, ShellSettingChange};
use flaxative_core::voice::NotificationSoundPack;
use flaxative_core::{App, UserAction};
use iced::widget::{Column, button, column, container, row, slider, space, svg, text, toggler};
use iced::{Background, Border, Center, Fill, Padding, Pixels};
use std::collections::{BTreeMap, BTreeSet};

use super::{BODY_SIZE, Choice, dropdown, section};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::form;
use crate::widgets::slider::{RESET_SLOT, reset_button};

/// Layout anchors shared by cue volume controls, for inspection without pixel guesses.
pub const SOUND_VOLUME_TRACK_ID: &str = "notification-sound-volume-track";
pub const SOUND_VOLUME_RESET_ID: &str = "notification-sound-volume-reset";

/// `.label { line-height: 1.25rem }` of the form `Switch`, its description's too.
const LINE_HEIGHT: f32 = 20.0;
/// `.container { min-height: 2.75rem; padding: 0.25rem 0 }` of a form row.
const ROW_MIN_HEIGHT: f32 = 44.0;
const ROW_PADDING: f32 = 4.0;
/// `.container { gap: 1rem }`: between a row's words and its control.
const ROW_GAP: f32 = 16.0;
/// `.labelContainer { gap: 0.25rem }`.
const LABEL_GAP: f32 = 4.0;
/// `.comboboxWrap { width: 8rem }`: the inactive timeout's dropdown.
const TIMEOUT_WIDTH: f32 = 128.0;
/// `.masterLabel { font-size: 0.9375rem }`.
const MASTER_LABEL_SIZE: f32 = 15.0;
/// `.masterDescription { font-size: 0.8125rem; line-height: 1.125rem }`, the reveal
/// button's size too.
const SMALL_SIZE: f32 = 13.0;
const SMALL_LINE_HEIGHT: f32 = 18.0;
/// `.masterHeader { min-height: 1.75rem }`, the reset button's size.
const RESET_BUTTON: f32 = 28.0;
const RESET_GLYPH: f32 = 16.0;
/// `.previewLink { font-size: 0.75rem; line-height: 1rem }`, the slider's marks' size too.
const PREVIEW_SIZE: f32 = 12.0;
const PREVIEW_LINE_HEIGHT: f32 = 16.0;
/// The slider's value on its right.
const VALUE_WIDTH: f32 = 48.0;
/// A row of the sound list: `height: 3.5rem; padding: 0 0.75rem`.
const SOUND_ROW_HEIGHT: f32 = 56.0;
const SOUND_ROW_PADDING: f32 = 12.0;
/// `.content { gap: 0.875rem }`.
const CONTENT_GAP: f32 = 14.0;
/// `.masterRow`, `.soundListFrame`: `border-radius: 0.5rem`, `padding: 0.75rem`.
const CARD_RADIUS: f32 = 8.0;
const CARD_PADDING: f32 = 12.0;
/// `.revealButton { min-height: 2rem; padding: 0.3125rem 0.75rem; gap: 0.375rem }`, its
/// caret.
const REVEAL_HEIGHT: f32 = 32.0;
const REVEAL_GAP: f32 = 6.0;
const CARET: f32 = 16.0;

/// A section of the tab built here, by its skeleton id (`flaxative_core::settings_tabs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationsSection {
    General,
    MentionPreference,
    Sounds,
    /// "Text-to-speech notifications" (read aloud Task 15).
    TextToSpeech,
}

impl NotificationsSection {
    /// The section with this skeleton id; `None` for one that is not built here.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "notifications" => Some(Self::General),
            "mention-preference" => Some(Self::MentionPreference),
            "sounds" => Some(Self::Sounds),
            "text-to-speech" => Some(Self::TextToSpeech),
            _ => None,
        }
    }
}

/// What a section of the Notifications tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotificationsModel {
    General(Box<GeneralSection>),
    MentionPreference(Box<MentionSection>),
    Sounds(Box<SoundsSection>),
    /// Read aloud's section (`TextToSpeech.tsx`).
    TextToSpeech(TtsSection),
}

/// What the user did on the Notifications tab, but the desktop notifications switch
/// ([`super::Message::NotificationsToggled`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Enable unread message badge".
    UnreadBadge(bool),
    /// "Enable /tts speech playback" (synced field 49, read aloud).
    TtsCommand(bool),
    /// "Automatic message narration" (this machine's `[read_aloud]`).
    Narration(Narration),
    /// The callout's "Accessibility" link.
    OpenAccessibility,
    /// A choice of "Push notification inactive timeout", in seconds.
    InactiveTimeout(u32),
    /// A radio of "Mention preference".
    MentionPreference(MentionPreference),
    /// The master volume slider, in percent.
    MasterVolume(u8),
    /// The master volume's reset button.
    ResetMasterVolume,
    /// "Disable all notification sounds".
    AllSoundsDisabled(bool),
    /// A sound's switch: `true` plays it.
    Sound(NotificationSound, bool),
    /// A sound's "Preview sound".
    Preview(NotificationSound),
    /// A sound's volume slider, in percent.
    SoundVolume(NotificationSound, u8),
    /// A sound's reset button: it follows the master volume again.
    ResetSoundVolume(NotificationSound),
    /// Select the whole-pack default.
    SoundPack(NotificationSoundPack),
    /// Change one cue's pack override.
    SoundPackOverride(NotificationSound, SoundPackOverride),
    /// Audition all cues in one pack.
    PreviewSoundPack,
    /// Reset the selected pack and every per-cue override.
    ResetSoundPack,
    /// Choose a device-local custom sound for this cue.
    UploadCustomSound(NotificationSound),
    /// Remove the device-local custom sound for this cue.
    DeleteCustomSound(NotificationSound),
    /// "Show more sound effects" / "Show fewer sound effects": the screen's own.
    ToggleMoreSounds,
}

/// The section `section` of the page; `None` until the local settings are loaded.
#[must_use]
pub fn model(app: &App, section: NotificationsSection) -> Option<NotificationsModel> {
    app.machine.settings.as_ref()?;
    let page = notif_prefs::notifications_page(app);
    Some(match section {
        NotificationsSection::General => NotificationsModel::General(Box::new(page.general)),
        NotificationsSection::MentionPreference => {
            NotificationsModel::MentionPreference(Box::new(page.mention))
        }
        NotificationsSection::Sounds => NotificationsModel::Sounds(Box::new(page.sounds)),
        NotificationsSection::TextToSpeech => NotificationsModel::TextToSpeech(TtsSection {
            tts_command: flaxative_core::selectors::settings_pages::accessibility(app)
                .enable_tts_command,
            narration: app
                .machine
                .settings
                .as_ref()
                .map(|settings| settings.read_aloud.narration)
                .unwrap_or_default(),
        }),
    })
}

/// The Text-to-speech section's model (read aloud spec §10.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TtsSection {
    pub tts_command: bool,
    pub narration: Narration,
}

/// The section's strings (`TextToSpeech.tsx:17-56`), word for word.
pub const TEXT_TO_SPEECH_TITLE: &str = "Text-to-speech notifications";
pub const ENABLE_TTS: &str = "Enable /tts speech playback";
pub const ENABLE_TTS_DESCRIPTION: &str =
    "Let /tts read your message aloud. Disabling the setting keeps those commands as regular text.";
pub const ADJUST_SPEED: &str = "Adjust playback speed in";
pub const ACCESSIBILITY_LINK: &str = "Accessibility";
pub const AUTOMATIC_NARRATION: &str = "Automatic message narration";
pub const AUTOMATIC_NARRATION_DESCRIPTION: &str =
    "Converts incoming content to speech, regardless of whether it came from /tts.";
pub const EVERY_CHANNEL: &str = "Every channel";
pub const EVERY_CHANNEL_DESCRIPTION: &str =
    "Let every incoming message be spoken, regardless of which channel is open.";
pub const ACTIVE_CHANNEL_ONLY: &str = "Active channel only";
pub const ACTIVE_CHANNEL_ONLY_DESCRIPTION: &str =
    "Narrates only the channel you're viewing. Narration follows you between channels.";
pub const NEVER_AUTOMATICALLY: &str = "Never automatically";
pub const NEVER_AUTOMATICALLY_DESCRIPTION: &str =
    "Remain silent unless someone runs /tts in the channel you're viewing.";

const fn prefs(action: NotificationPrefsAction) -> UserAction {
    UserAction::Shell(ShellAction::NotificationPrefs(action))
}

/// The store's action for `message`; `None` for the screen's own message, a timeout the page
/// does not offer, or a sound control while every sound is off (the message was sent for an
/// older state).
#[must_use]
pub fn update(message: Message, app: &App) -> Option<UserAction> {
    let page = notif_prefs::notifications_page(app);
    let sounds_on = !page.sounds.master_disabled;
    match message {
        Message::UnreadBadge(on) => Some(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::UnreadBadge(on),
        ))),
        // Read aloud (Task 15): written only when it changes.
        Message::TtsCommand(on) => (on
            != flaxative_core::selectors::settings_pages::accessibility(app).enable_tts_command)
            .then(|| {
                UserAction::Settings(SettingsAction::WritePrefs(vec![
                    PrefsChange::EnableTtsCommand(on),
                ]))
            }),
        Message::Narration(mode) => Some(UserAction::Settings(SettingsAction::Local(
            LocalChange::Narration(mode),
        ))),
        Message::OpenAccessibility => Some(UserAction::OpenSettings(Some(
            flaxative_core::SettingsTab::Accessibility,
        ))),
        Message::InactiveTimeout(seconds) => page
            .general
            .inactive_timeout
            .options
            .iter()
            .any(|option| option.seconds == seconds)
            .then(|| prefs(NotificationPrefsAction::SetAfkTimeout(seconds))),
        Message::MentionPreference(preference) => Some(prefs(
            NotificationPrefsAction::SetMentionPreference(preference),
        )),
        Message::MasterVolume(percent) => sounds_on.then(|| {
            prefs(NotificationPrefsAction::SetMasterVolume(
                percent.min(MASTER_VOLUME_MAX),
            ))
        }),
        Message::ResetMasterVolume => page.sounds.can_reset_master.then(|| {
            prefs(NotificationPrefsAction::SetMasterVolume(
                MASTER_VOLUME_DEFAULT,
            ))
        }),
        Message::AllSoundsDisabled(off) => {
            Some(prefs(NotificationPrefsAction::SetAllSoundsDisabled(off)))
        }
        Message::Sound(sound, on) => {
            sounds_on.then(|| prefs(NotificationPrefsAction::SetSoundEnabled(sound, on)))
        }
        Message::Preview(sound) => {
            sounds_on.then(|| prefs(NotificationPrefsAction::PreviewSound(sound)))
        }
        Message::SoundVolume(sound, percent) => {
            sounds_on.then(|| prefs(NotificationPrefsAction::SetSoundVolume(sound, percent)))
        }
        Message::ResetSoundVolume(sound) => page
            .sounds
            .sounds
            .iter()
            .any(|row| row.sound == sound && row.can_reset_volume)
            .then(|| prefs(NotificationPrefsAction::ResetSoundVolume(sound))),
        Message::SoundPack(pack) => Some(prefs(NotificationPrefsAction::SetSoundPack(pack))),
        Message::SoundPackOverride(sound, choice) => Some(prefs(
            NotificationPrefsAction::SetSoundPackOverride(sound, choice),
        )),
        Message::PreviewSoundPack => sounds_on.then(|| {
            prefs(NotificationPrefsAction::PreviewSoundPack(page.sounds.sound_pack))
        }),
        Message::ResetSoundPack => Some(prefs(NotificationPrefsAction::ResetSoundPack)),
        Message::UploadCustomSound(_) | Message::DeleteCustomSound(_) => None,
        Message::ToggleMoreSounds => None,
    }
}

/// Draws a section; `expanded`: the sound list shows every sound.
pub fn view<'a>(model: &NotificationsModel, expanded: bool) -> Element<'a, super::Message> {
    view_with_custom(model, expanded, &BTreeMap::new(), &BTreeSet::new(), None)
}

/// Draws notification controls with metadata for confirmed device-local custom sounds.
pub fn view_with_custom<'a>(
    model: &NotificationsModel,
    expanded: bool,
    custom_sounds: &BTreeMap<NotificationSound, String>,
    pending: &BTreeSet<NotificationSound>,
    error: Option<&str>,
) -> Element<'a, super::Message> {
    match model {
        NotificationsModel::General(general) => general_view(general),
        NotificationsModel::MentionPreference(mention) => mention_view(mention),
        NotificationsModel::Sounds(sounds) => {
            sounds_view(sounds, expanded, custom_sounds, pending, error)
                .map(super::Message::Notifications)
        }
        NotificationsModel::TextToSpeech(tts) => tts_view(*tts).map(super::Message::Notifications),
    }
}

/// Text-to-speech (`TextToSpeech.tsx`): the `/tts` switch, the callout with its link to
/// Accessibility, the narration radios.
fn tts_view<'a>(tts: TtsSection) -> Element<'a, Message> {
    let toggle = toggler(tts.tts_command)
        .size(20)
        .on_toggle(Message::TtsCommand)
        .style(palette::toggler::form);
    let link = button(text(ACCESSIBILITY_LINK).size(BODY_SIZE))
        .padding(0)
        .on_press(Message::OpenAccessibility)
        .style(|theme: &Theme, _| button::Style {
            text_color: theme.colors().text_link,
            ..button::Style::default()
        });
    let callout = container(
        row![
            svg(icons::svg(IconName::Info))
                .width(16)
                .height(16)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
            text(ADJUST_SPEED).size(BODY_SIZE),
            link,
            text(".").size(BODY_SIZE),
        ]
        .spacing(DARK.spacing.s1)
        .align_y(Center),
    )
    .padding(DARK.spacing.s3)
    .width(Fill)
    .style(|theme: &Theme| container::Style {
        background: Some(Background::Color(theme.colors().background_secondary)),
        border: Border {
            radius: 8.0.into(),
            ..Border::default()
        },
        ..container::Style::default()
    });
    let options = [
        (
            Narration::EveryChannel,
            EVERY_CHANNEL,
            Some(EVERY_CHANNEL_DESCRIPTION),
        ),
        (
            Narration::CurrentChannel,
            ACTIVE_CHANNEL_ONLY,
            Some(ACTIVE_CHANNEL_ONLY_DESCRIPTION),
        ),
        (
            Narration::Never,
            NEVER_AUTOMATICALLY,
            Some(NEVER_AUTOMATICALLY_DESCRIPTION),
        ),
    ];
    let narration = column![
        form_row(
            AUTOMATIC_NARRATION,
            Some(AUTOMATIC_NARRATION_DESCRIPTION),
            space().into()
        ),
        form::radio_group(&options, Some(tts.narration), Message::Narration),
    ]
    .spacing(DARK.spacing.s3);
    let content = column![
        form_row(ENABLE_TTS, Some(ENABLE_TTS_DESCRIPTION), toggle.into()),
        callout,
        narration,
    ]
    .spacing(DARK.spacing.s4)
    .width(Fill);
    section(TEXT_TO_SPEECH_TITLE, None, Some(content.into()))
}

/// General: the two switches, then the inactive timeout (`.container { gap: 1rem }`).
fn general_view<'a>(general: &GeneralSection) -> Element<'a, super::Message> {
    let timeout = &general.inactive_timeout;
    let choices: Vec<Choice<u32>> = timeout
        .options
        .iter()
        .map(|option| Choice::new(option.seconds, option.label.clone()))
        .collect();
    let selected = u32::from(timeout.selected_minutes) * 60;
    let control = dropdown(&choices, &selected, TIMEOUT_WIDTH, |seconds| {
        super::Message::Notifications(Message::InactiveTimeout(seconds))
    });
    let content = column![
        form_switch(
            &general.desktop_notifications,
            Some(super::Message::NotificationsToggled)
        ),
        form_switch(
            &general.unread_badge,
            Some(|on| super::Message::Notifications(Message::UnreadBadge(on)))
        ),
        form_row(timeout.label, Some(&timeout.description), control),
    ]
    .spacing(DARK.spacing.s4)
    .width(Fill);
    section(general.title, None, Some(content.into()))
}

/// Mention preference: the radio group (`RadioGroup`, a description under each name).
fn mention_view<'a>(mention: &MentionSection) -> Element<'a, super::Message> {
    let options: Vec<(MentionPreference, &str, Option<&str>)> = mention
        .options
        .iter()
        .map(|option| (option.value, option.name, Some(option.description)))
        .collect();
    let selected = mention
        .options
        .iter()
        .find(|option| option.selected)
        .map(|option| option.value);
    let group = form::radio_group(&options, selected, |preference| {
        super::Message::Notifications(Message::MentionPreference(preference))
    });
    section(mention.title, None, Some(group))
}

/// Sounds: the master volume card, "Disable all notification sounds", the sound list and
/// its reveal button.
fn sounds_view<'a>(
    sounds: &SoundsSection,
    expanded: bool,
    custom_sounds: &BTreeMap<NotificationSound, String>,
    pending: &BTreeSet<NotificationSound>,
    error: Option<&str>,
) -> Element<'a, Message> {
    let mut list = Column::new().width(Fill);
    let mut shown: Vec<&SoundRow> = sounds
        .sounds
        .iter()
        .filter(|sound| expanded || sound.common)
        .collect();
    shown.sort_by_key(|row| display_position(row.sound));
    for (index, sound) in shown.into_iter().enumerate() {
        if index > 0 {
            list = list.push(super::border());
        }
        list = list.push(sound_row(
            sound,
            custom_sounds.get(&sound.sound).cloned(),
            pending.contains(&sound.sound),
        ));
    }
    let mut content = column![
        sound_pack_card(sounds),
        master_card(sounds),
        form_switch(&sounds.disable_all, Some(Message::AllSoundsDisabled)),
    ]
    .spacing(CONTENT_GAP)
    .width(Fill);
    if let Some(label) = &sounds.volume_overrides_label {
        content = content.push(text(label.clone()).size(SMALL_SIZE).style(muted));
    }
    content = content.push(card(list.into(), 0.0));
    if sounds.sounds.iter().any(|sound| !sound.common) {
        let label = if expanded {
            sounds.show_fewer_label
        } else {
            sounds.show_more_label
        };
        content = content.push(container(reveal_button(label, expanded)).center_x(Fill));
    }
    if let Some(error) = error {
        content = content.push(text(error.to_owned()).size(PREVIEW_SIZE).style(muted));
    }
    section(sounds.title, None, Some(content.into()))
}

/// The whole-pack default, a sequential audition, and the reset for the per-cue mix.
fn sound_pack_card<'a>(sounds: &SoundsSection) -> Element<'a, Message> {
    let choices: Vec<_> = NotificationSoundPack::ALL
        .into_iter()
        .map(|pack| Choice::new(pack, pack.label()))
        .collect();
    let selector = dropdown(&choices, &sounds.sound_pack, 152.0, Message::SoundPack);
    let preview = button(text(sounds.sound_pack_preview_label).size(SMALL_SIZE))
        .on_press_maybe(
            (!sounds.sound_pack_preview_disabled).then_some(Message::PreviewSoundPack),
        )
        .style(palette::button::secondary);
    let reset = button(text(sounds.sound_pack_reset_label).size(SMALL_SIZE))
        .on_press(Message::ResetSoundPack)
        .style(palette::button::ghost);
    card(
        column![
            form_row(sounds.sound_pack_label, None, selector),
            text("Pack preview uses master volume; individual previews use their own volume.")
                .size(PREVIEW_SIZE)
                .style(muted),
            row![space().width(Fill), preview, reset]
                .spacing(DARK.spacing.s2)
                .align_y(Center),
        ]
        .spacing(DARK.spacing.s2)
        .width(Fill)
        .into(),
        CARD_PADDING,
    )
}

/// Where a sound's row is drawn: the original's list order (`SoundLabels.ts:76-90`), where
/// the camera's sounds come before the screen share's although `NotificationSound::ALL`
/// (append-only) has them last. The client's own sounds (the stream sounds, #1527) follow.
fn display_position(sound: NotificationSound) -> usize {
    const ORDER: [NotificationSound; 17] = [
        NotificationSound::Mute,
        NotificationSound::Unmute,
        NotificationSound::Deafen,
        NotificationSound::Undeafen,
        NotificationSound::UserJoin,
        NotificationSound::UserLeave,
        NotificationSound::UserMove,
        NotificationSound::ViewerJoin,
        NotificationSound::ViewerLeave,
        NotificationSound::VoiceDisconnect,
        NotificationSound::IncomingCall,
        NotificationSound::CameraOn,
        NotificationSound::CameraOff,
        NotificationSound::ScreenShareStart,
        NotificationSound::ScreenShareStop,
        // The client's own (#1527), after the original's list.
        NotificationSound::UserStreamStart,
        NotificationSound::UserStreamStop,
    ];
    ORDER
        .iter()
        .position(|listed| *listed == sound)
        .unwrap_or(ORDER.len())
}

/// `.masterRow`: the label and the reset button, the description, the slider with its
/// value and marks.
fn master_card<'a>(sounds: &SoundsSection) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let mut header = row![
        text(sounds.master_label)
            .size(MASTER_LABEL_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .width(Fill)
    ]
    .align_y(Center)
    .height(RESET_BUTTON);
    if sounds.can_reset_master {
        header = header.push(
            button(
                container(
                    svg(icons::svg(IconName::ArrowCounterClockwise))
                        .width(RESET_GLYPH)
                        .height(RESET_GLYPH)
                        .style(palette::svg::icon),
                )
                .center(Fill),
            )
            .width(RESET_BUTTON)
            .height(RESET_BUTTON)
            .padding(0)
            .on_press(Message::ResetMasterVolume)
            .style(palette::button::ghost),
        );
    }
    let mut marks = row![].width(Fill);
    for (index, mark) in sounds.master_markers.iter().enumerate() {
        if index > 0 {
            marks = marks.push(space().width(Fill));
        }
        marks = marks.push(
            text(format!("{mark}%"))
                .size(PREVIEW_SIZE)
                .line_height(Pixels(PREVIEW_LINE_HEIGHT))
                .style(muted),
        );
    }
    let slider_block = column![
        volume_slider(
            sounds.master_max,
            sounds.master_volume,
            sounds.master_disabled,
            None,
            Message::MasterVolume,
        ),
        container(marks).padding(Padding {
            right: VALUE_WIDTH + spacing.s3,
            ..Padding::ZERO
        }),
    ]
    .spacing(spacing.s1);
    let body = column![
        header,
        text(sounds.master_description)
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(muted),
        slider_block,
    ]
    .spacing(spacing.s2)
    .width(Fill);
    card(body.into(), CARD_PADDING)
}

/// A volume slider with its value on the right, at half opacity while every sound is off.
fn volume_slider<'a>(
    max: u8,
    value: u8,
    disabled: bool,
    track_id: Option<&'static str>,
    on_change: impl Fn(u8) -> Message + 'a,
) -> Element<'a, Message> {
    let rail = slider(0..=max, value, on_change)
        .width(Fill)
        .style(move |theme: &Theme, status| {
            let style = palette::slider::default(theme, status);
            if disabled { dim_slider(style) } else { style }
        });
    let mut track = container(rail).width(Fill);
    if let Some(id) = track_id {
        track = track.id(iced::widget::Id::new(id));
    }
    row![
        track,
        text(format!("{value}%"))
            .size(BODY_SIZE)
            .width(VALUE_WIDTH)
            .style(palette::text::secondary),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

/// A row of the sound list (`SwitchGroupCustomItem`): the label with "Preview sound" under
/// it, the switch at the end, then its volume slider and reset button.
fn sound_row<'a>(
    sound: &SoundRow,
    custom_file_name: Option<String>,
    pending: bool,
) -> Element<'a, Message> {
    let kind = sound.sound;
    let enabled = !sound.disabled;
    let has_custom = custom_file_name.is_some();
    let pack_choices: Vec<_> = SoundPackOverride::ALL
        .into_iter()
        .map(|choice| Choice::new(choice, choice.label()))
        .collect();
    let preview = button(
        text(sound.preview_label)
            .size(PREVIEW_SIZE)
            .line_height(Pixels(PREVIEW_LINE_HEIGHT))
            .style(if enabled { palette::text::link } else { muted }),
    )
    .padding(0)
    .on_press_maybe(enabled.then_some(Message::Preview(kind)))
    .style(|_theme: &Theme, _status| button::Style::default());
    let words = column![
        text(sound.label)
            .size(BODY_SIZE)
            .line_height(1.35)
            .font(FONT_SANS_SEMIBOLD),
        preview,
    ]
    .spacing(1.0)
    .width(Fill);
    let control = toggler(sound.on)
        .size(20)
        .on_toggle_maybe(enabled.then_some(move |on| Message::Sound(kind, on)))
        .style(palette::toggler::form);
    let pack = dropdown(
        &pack_choices,
        &sound.pack_override,
        124.0,
        move |choice| Message::SoundPackOverride(kind, choice),
    );
    let mut custom = column![
        custom_file_name.map_or_else(
            || text("No custom sound").size(PREVIEW_SIZE).style(muted),
            |name| text(name).size(PREVIEW_SIZE).style(muted),
        ),
        button(text(if pending { "Working…" } else if has_custom { "Replace" } else { "Upload" }).size(PREVIEW_SIZE))
            .padding(0)
            .on_press_maybe((!pending).then_some(Message::UploadCustomSound(kind)))
            .style(|_theme: &Theme, _status| button::Style::default()),
    ]
    .spacing(DARK.spacing.s1);
    if has_custom {
        custom = custom.push(
            button(text("Remove custom").size(PREVIEW_SIZE))
                .padding(0)
                .on_press_maybe((!pending).then_some(Message::DeleteCustomSound(kind)))
                .style(|_theme: &Theme, _status| button::Style::default()),
        );
    }
    let summary = container(
        row![
            words,
            column![custom, row![pack, control].spacing(DARK.spacing.s2).align_y(Center)]
                .spacing(DARK.spacing.s1)
                .align_x(iced::Alignment::End)
        ]
        .spacing(ROW_GAP)
        .align_y(Center),
    )
        .center_y(SOUND_ROW_HEIGHT)
        .padding(Padding {
            left: SOUND_ROW_PADDING,
            right: SOUND_ROW_PADDING,
            ..Padding::ZERO
        })
        .width(Fill);
    let reset: Element<'a, Message> = if sound.can_reset_volume {
        container(reset_button(Message::ResetSoundVolume(kind), sound.reset_volume_label))
            .id(iced::widget::Id::new(SOUND_VOLUME_RESET_ID))
            .width(RESET_SLOT)
            .height(RESET_SLOT)
            .into()
    } else {
        space().width(RESET_SLOT).into()
    };
    let volume = row![
        volume_slider(
            MASTER_VOLUME_MAX,
            sound.volume,
            sound.disabled,
            Some(SOUND_VOLUME_TRACK_ID),
            move |percent| Message::SoundVolume(kind, percent),
        ),
        reset,
    ]
    .spacing(DARK.spacing.s2)
    .align_y(Center)
    .height(RESET_SLOT);
    column![
        summary,
        container(volume).padding(Padding {
            left: SOUND_ROW_PADDING,
            right: SOUND_ROW_PADDING,
            bottom: DARK.spacing.s2,
            ..Padding::ZERO
        }),
    ]
    .width(Fill)
    .into()
}

/// `.revealButton`: a pill with the label and a caret, turned up while the list is open.
fn reveal_button<'a>(label: &'static str, expanded: bool) -> Element<'a, Message> {
    let caret = if expanded {
        IconName::CaretUp
    } else {
        IconName::CaretDown
    };
    button(
        row![
            text(label).size(SMALL_SIZE).font(FONT_SANS_SEMIBOLD),
            svg(icons::svg(caret))
                .width(CARET)
                .height(CARET)
                .style(palette::svg::icon_muted),
        ]
        .spacing(REVEAL_GAP)
        .align_y(Center),
    )
    .height(REVEAL_HEIGHT)
    .padding(Padding {
        top: 5.0,
        bottom: 5.0,
        left: 12.0,
        right: 12.0,
    })
    .on_press(Message::ToggleMoreSounds)
    .style(|theme: &Theme, status| {
        let colors = theme.colors();
        // `color-mix(in srgb, var(--background-secondary) 92%, var(--text-primary) 8%)`,
        // 12 % on hover.
        let share = match status {
            button::Status::Hovered | button::Status::Pressed => 12.0,
            _ => 8.0,
        };
        button::Style {
            background: Some(Background::Color(palette::mix(
                colors.background_secondary,
                colors.text_primary,
                share,
            ))),
            text_color: colors.text_primary,
            border: Border {
                color: colors.background_modifier_accent,
                width: 1.0,
                radius: (REVEAL_HEIGHT / 2.0).into(),
            },
            ..button::Style::default()
        }
    })
    .into()
}

/// `.masterRow`, `.soundListFrame`: a bordered card on `--background-secondary`.
fn card<'a, M: 'a>(content: Element<'a, M>, padding: f32) -> Element<'a, M> {
    container(content)
        .padding(padding)
        .width(Fill)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                border: Border {
                    color: colors.background_modifier_accent,
                    width: 1.0,
                    radius: CARD_RADIUS.into(),
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// A form `Switch`: the label, its description under it, the switch at the end; inert and
/// at half opacity when disabled.
fn form_switch<'a, M: 'a>(
    switch: &PrefSwitch,
    on_toggle: Option<impl Fn(bool) -> M + 'a>,
) -> Element<'a, M> {
    let control = toggler(switch.on)
        .size(20)
        .on_toggle_maybe(on_toggle.filter(|_| !switch.disabled))
        .style(palette::toggler::form);
    form_row(switch.label, switch.description, control.into())
}

/// A form row: the label (medium) and an optional description in `--text-primary-muted` on
/// the left, the control on the right, 44 px high at least.
pub(super) fn form_row<'a, M: 'a>(
    label: &str,
    description: Option<&str>,
    control: Element<'a, M>,
) -> Element<'a, M> {
    let mut words = column![
        text(label.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
    ]
    .spacing(LABEL_GAP)
    .width(Fill);
    if let Some(description) = description {
        words = words.push(
            text(description.to_owned())
                .size(BODY_SIZE)
                .line_height(Pixels(LINE_HEIGHT))
                .style(muted),
        );
    }
    let control = container(control).center_y(ROW_MIN_HEIGHT - 2.0 * ROW_PADDING);
    container(row![words, control].spacing(ROW_GAP).align_y(Center))
        .padding(Padding {
            top: ROW_PADDING,
            bottom: ROW_PADDING,
            ..Padding::ZERO
        })
        .width(Fill)
        .into()
}

/// `--text-primary-muted`.
fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

/// The slider at half opacity while every sound is off.
fn dim_slider(style: slider::Style) -> slider::Style {
    let dim = |background: Background| match background {
        Background::Color(color) => Background::Color(color.scale_alpha(0.5)),
        other => other,
    };
    slider::Style {
        rail: slider::Rail {
            backgrounds: (dim(style.rail.backgrounds.0), dim(style.rail.backgrounds.1)),
            ..style.rail
        },
        handle: slider::Handle {
            background: dim(style.handle.background),
            border_color: style.handle.border_color.scale_alpha(0.5),
            ..style.handle
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_order_lists_every_sound_once() {
        let mut positions: Vec<usize> = NotificationSound::ALL
            .into_iter()
            .map(display_position)
            .collect();
        positions.sort_unstable();
        positions.dedup();
        assert_eq!(positions.len(), NotificationSound::ALL.len());
        assert!(
            positions
                .iter()
                .all(|at| *at < NotificationSound::ALL.len())
        );
    }
}
