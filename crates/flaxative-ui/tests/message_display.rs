//! The message display settings in the chat (Settings plan Task 11; spec §7): Comfy or
//! Dense, the space between message groups, the chat font size and "Hide user avatars"; the
//! window's zoom and its keys; every time and date of the chat through the one formatter
//! (`flaxative_core::time::format`). The rows are laid out by iced's widget protocol with the
//! software renderer, no window and no GPU.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

use flaxative_core::selectors::MessageListItem;
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::appearance::AppearanceAction;
use flaxative_core::settings::queue::PrefsChange;
use flaxative_core::settings::{LocalChange, SettingsAction};
use flaxative_core::time::TimeSettings;
use flaxative_core::{App, MessageRecord, MessageState, UserAction};
use flaxative_ui::keybinds::{self, Chord, Command, Context, Focus, Key, Zoom};
use flaxative_ui::screens::main::messages;
use flaxative_ui::widgets::day_separator;
use flaxative_ui::widgets::message_content::embed;
use flaxative_ui::widgets::message_list::{MessageList, dividers};
use flaxative_ui::widgets::message_row::{self, RowCtx};
use flaxative_ui::widgets::rich_text::{self, RenderCtx, TextDisplay};
use flaxative_ui::widgets::text_selection::RowSelection;
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{Message, Snowflake, TimeFormat, TimestampFormat};
use iced::Rectangle;
use serde_json::json;
use time::UtcOffset;
use time::macros::{date, datetime};

mod common;
mod headless;
use common::{ADA, NEW, app_with_history_in_zone, message, user};
use headless::{Harness, pixel};

/// `--message-compact-gap` and `dense.avatarSize` (`MessageLayoutSpec.ts:108-116`).
const DENSE_GAP: f32 = 4.0;
const DENSE_AVATAR: f32 = 16.0;

/// Logged in, the local settings loaded (UTC), #general open with `history`.
fn app(history: Vec<Message>) -> App {
    app_with_history_in_zone(0, history)
}

fn settings(app: &mut App, action: SettingsAction) {
    user(app, UserAction::Settings(action));
}

fn write(app: &mut App, patch: UserSettingsPatch) {
    settings(app, SettingsAction::Write(Box::new(patch)));
}

fn dense(app: &mut App) {
    write(
        app,
        UserSettingsPatch {
            message_display_compact: Some(true),
            ..UserSettingsPatch::default()
        },
    );
    assert!(settings_pages::message_display(app).compact);
}

fn appearance(app: &mut App, action: AppearanceAction) {
    settings(app, SettingsAction::Appearance(action));
}

fn time_format(app: &mut App, time: TimeFormat, date: TimestampFormat) {
    write(
        app,
        UserSettingsPatch {
            time_format: Some(time),
            timestamp_format: Some(date),
            ..UserSettingsPatch::default()
        },
    );
}

/// The row of `record` alone, as the list draws it.
fn row<'a>(app: &'a App, record: &MessageRecord, grouped: bool) -> flaxative_ui::Element<'a, ()> {
    let spoilers: &'static BTreeSet<usize> = Box::leak(Box::new(BTreeSet::new()));
    let attachments: &'static HashSet<Snowflake> = Box::leak(Box::new(HashSet::new()));
    let ctx = RowCtx {
        app,
        guild: Some(common::GUILD),
        utc_offset: UtcOffset::UTC,
        now_unix: datetime!(2026-11-10 12:00 UTC).unix_timestamp(),
        media: None,
        nodes: None,
        revealed_spoilers: spoilers,
        revealed_attachments: attachments,
        selection: RowSelection::Off,
        poll: None,
    };
    message_row::view(record, grouped, &ctx).map(|_| ())
}

fn record(message: Message) -> MessageRecord {
    MessageRecord {
        message,
        state: MessageState::Sent,
    }
}

/// The texts of `element` with their bounds, and its height.
fn laid_out(
    harness: &mut Harness,
    element: flaxative_ui::Element<'_, ()>,
) -> (Vec<(String, Rectangle)>, f32) {
    let mut frame = harness.frame(element);
    let height = frame.node().size().height;
    (harness.placed(&mut frame), height)
}

fn find<'t>(placed: &'t [(String, Rectangle)], text: &str) -> &'t Rectangle {
    &placed
        .iter()
        .find(|(shown, _)| shown == text)
        .unwrap_or_else(|| panic!("{text:?} is drawn: {placed:?}"))
        .1
}

fn centre_y(bounds: &Rectangle) -> f32 {
    bounds.y + bounds.height / 2.0
}

fn hello() -> Message {
    message(NEW, ADA, "2026-11-10T09:01:00Z", "hello there")
}

fn author(app: &App) -> String {
    messages::model(app, &messages::State::default()).rows[0]
        .author
        .clone()
}

#[test]
fn mention_tint_survives_a_transparent_theme_across_the_row() {
    use flaxative_ui::{
        testing::Offscreen,
        theme::{Skin, Theme},
    };
    let sheet = flaxative_core::theme_css::Theme::parse(
        "[class*='messageMentioned_'] { background: transparent }",
    )
    .unwrap();
    let skin = Skin::new(&sheet, Theme::DARK, iced::Size::new(640.0, 100.0), false).unwrap();
    let app = app(vec![hello()]);
    let mut item = record(hello());
    let mut renderer = Offscreen::tiny_skia().with_theme(skin.theme());
    let mut draw = |item: &MessageRecord| {
        renderer.render(row(&app, item, false).map(|_| unreachable!()), (640, 100))
    };
    let plain = draw(&item);
    item.message.mention_everyone = true;
    let marked = draw(&item);
    for x in [320, 600] {
        let before = plain.get_pixel(x, 20);
        let after = marked.get_pixel(x, 20);
        assert!(
            after[0] > before[0] && after[1] > before[1],
            "{before:?} -> {after:?}"
        );
    }
}

#[test]
fn cozy_header_shows_local_day_and_explicit_clock() {
    let mut app = app(vec![hello()]);
    time_format(&mut app, TimeFormat::TwentyFourHour, TimestampFormat::Auto);
    let mut harness = Harness::new();
    for (at, expected) in [
        ("2026-11-10T09:01:00Z", "Today at 09:01"),
        ("2026-11-09T17:06:00Z", "Yesterday at 17:06"),
    ] {
        let item = record(message(NEW, ADA, at, "hello"));
        let (placed, _) = laid_out(&mut harness, row(&app, &item, false));
        find(&placed, expected);
    }
}

#[test]
fn dense_row_has_time_then_name_then_text() {
    let mut app = app(vec![hello()]);
    let name = author(&app);
    let message = record(hello());
    let mut harness = Harness::new();

    // Comfy, for comparison: the name, then the time, on the line above the text.
    let (placed, _) = laid_out(&mut harness, row(&app, &message, false));
    let (time, who) = (find(&placed, "Today at 9:01 AM"), find(&placed, &name));
    assert!(who.x < time.x, "Comfy: the name comes first");

    dense(&mut app);
    let (placed, height) = laid_out(&mut harness, row(&app, &message, false));
    let (time, who) = (*find(&placed, "9:01 AM"), *find(&placed, &name));
    // `--message-compact-horizontal-padding`: the time starts the row.
    assert_eq!(time.x, 16.0);
    assert!(time.x + time.width <= who.x, "the time, then the name");
    assert!(
        (centre_y(&time) - centre_y(&who)).abs() < 1.0,
        "on one line: {time:?} {who:?}"
    );
    // One line: padding, 22 px, padding (the group spacing of Dense is 0 by default).
    assert_eq!(height, 2.0 + 22.0 + 2.0);

    // The text is drawn after the name, on the same line.
    let frame = harness.frame(row(&app, &message, false));
    let pixels = harness.draw(&frame, iced::Point::ORIGIN, "dense_row");
    let lit = |from: f32, to: f32| {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "px"
        )]
        let (from, to, y) = (from as usize, to as usize, centre_y(&who) as usize);
        (from..to).any(|x| (y - 4..y + 4).any(|y| pixel(&pixels, x, y)[..3] != [0, 0, 0]))
    };
    let after_name = who.x + who.width;
    assert!(
        lit(after_name + 6.0, after_name + 60.0),
        "the text follows the name"
    );
}

#[test]
fn dense_has_no_avatar_column_unless_asked() {
    let mut app = app(vec![hello()]);
    let name = author(&app);
    let message = record(hello());
    let mut harness = Harness::new();

    // Comfy: the 40 px avatar column before the name.
    let (placed, _) = laid_out(&mut harness, row(&app, &message, false));
    assert!(find(&placed, &name).x >= 16.0 + 40.0);

    // Dense, "Hide user avatars" on (the default): the name right after the time.
    dense(&mut app);
    assert!(!settings_pages::message_display(&app).show_avatars);
    let (placed, _) = laid_out(&mut harness, row(&app, &message, false));
    let (time, who) = (find(&placed, "9:01 AM"), find(&placed, &name));
    assert_eq!(who.x - (time.x + time.width), DENSE_GAP);

    // Off: the 16 px avatar between them.
    settings(
        &mut app,
        SettingsAction::WritePrefs(vec![PrefsChange::ShowUserAvatarsInCompactMode(true)]),
    );
    assert!(settings_pages::message_display(&app).show_avatars);
    let (placed, _) = laid_out(&mut harness, row(&app, &message, false));
    let (time, who) = (find(&placed, "9:01 AM"), find(&placed, &name));
    assert_eq!(
        who.x - (time.x + time.width),
        DENSE_GAP + DENSE_AVATAR + DENSE_GAP
    );
}

#[test]
fn group_spacing_separates_groups_not_rows() {
    let first = record(hello());
    let second = record(message(NEW + 1, ADA, "2026-11-10T09:02:00Z", "again"));
    let mut app = app(vec![first.message.clone(), second.message.clone()]);
    let mut harness = Harness::new();
    let heights = |app: &App, harness: &mut Harness| {
        (
            laid_out(harness, row(app, &first, false)).1,
            laid_out(harness, row(app, &second, true)).1,
        )
    };

    // Comfy at its default, 16 px; then 24 px.
    let (start, grouped) = heights(&app, &mut harness);
    appearance(&mut app, AppearanceAction::SetGroupSpacing(24.0));
    assert_eq!(settings_pages::message_display(&app).group_spacing, 24.0);
    let (start_24, grouped_24) = heights(&app, &mut harness);
    assert_eq!(start_24 - start, 8.0, "the first row of a group moves");
    assert_eq!(grouped_24, grouped, "a grouped row does not");

    // Dense has its own member, 0 by default: a group start is as high as a grouped row.
    dense(&mut app);
    let (start, grouped) = heights(&app, &mut harness);
    assert_eq!(start, grouped);
    appearance(&mut app, AppearanceAction::SetGroupSpacing(16.0));
    let (start_16, grouped_16) = heights(&app, &mut harness);
    assert_eq!(start_16 - grouped_16, 16.0);
    assert_eq!(grouped_16, grouped);
    // Comfy kept its 24.
    write(
        &mut app,
        UserSettingsPatch {
            message_display_compact: Some(false),
            ..UserSettingsPatch::default()
        },
    );
    assert_eq!(settings_pages::message_display(&app).group_spacing, 24.0);
}

#[test]
fn font_size_scales_message_text_only() {
    let code = message(
        NEW + 1,
        ADA,
        "2026-11-10T09:02:00Z",
        "```\nlet a = 1;\nlet b = 2;\n```",
    );
    let mut app = app(vec![hello(), code.clone()]);
    let name = author(&app);
    let (text, code) = (record(hello()), record(code));
    let mut harness = Harness::new();

    let (placed, text_16) = laid_out(&mut harness, row(&app, &text, false));
    let (name_16, time_16) = (*find(&placed, &name), *find(&placed, "Today at 9:01 AM"));
    let code_16 = laid_out(&mut harness, row(&app, &code, true)).1;

    appearance(&mut app, AppearanceAction::SetFontSize(24.0));
    assert_eq!(settings_pages::message_display(&app).font_size, 24.0);
    let (placed, text_24) = laid_out(&mut harness, row(&app, &text, false));
    // The text's line: 22 px at 16 px, 33 px at 24 px.
    assert_eq!(text_24 - text_16, 11.0);
    // The name and the time keep their size.
    assert_eq!(*find(&placed, &name), name_16);
    assert_eq!(*find(&placed, "Today at 9:01 AM"), time_16);
    // A code block (0.75 em) grows with it.
    let code_24 = laid_out(&mut harness, row(&app, &code, true)).1;
    assert!(code_24 > code_16 + 8.0, "{code_16} → {code_24}");

    // An embed's text is in `em`s of it too.
    let embed: fluxer_proto::models::Embed = serde_json::from_value(json!({
        "type": "rich",
        "title": "A title",
        "description": "Some words that describe the link.",
    }))
    .expect("an embed");
    let display = embed::Display {
        render_embeds: true,
        inline_media: false,
        suppress: false,
        now_unix: 0,
        utc_offset: UtcOffset::UTC,
        time: TimeSettings::default(),
    };
    let embeds = [embed];
    let models = embed::models(&embeds, &display);
    let height = |font_size: f32, harness: &mut Harness| {
        let none = BTreeSet::new();
        let names = |_| String::new();
        let colors = |_| None;
        let render = RenderCtx {
            resolve_user: &names,
            resolve_channel: &names,
            resolve_role: &names,
            resolve_role_color: &colors,
            revealed_spoilers: &none,
            utc_offset: UtcOffset::UTC,
            now_unix: 0,
            emoji: None,
            animate_emoji: false,
            display: TextDisplay {
                font_size,
                ..TextDisplay::default()
            },
        };
        let ctx = embed::ViewCtx {
            images: None,
            elapsed: std::time::Duration::ZERO,
            autoplay: false,
            render,
            suppress: false,
            suppress_available: false,
            videos: None,
            spoilers: Default::default(),
        };
        let element = embed::view(&models[0], &ctx).map(|_| ());
        laid_out(harness, element).1
    };
    assert!(height(24.0, &mut harness) > height(16.0, &mut harness) + 8.0);
}

/// A message list of `records` whose `measure` counts its calls.
fn list<'a>(
    records: &'a [MessageRecord],
    metrics: u64,
    measured: &Rc<Cell<usize>>,
) -> flaxative_ui::Element<'a, ()> {
    let items = records
        .iter()
        .map(|record| MessageListItem::Message {
            record,
            grouped_with_previous: false,
            highlighted: false,
        })
        .collect();
    let counter = Rc::clone(measured);
    MessageList::new(
        items,
        move |_, _| {
            counter.set(counter.get() + 1);
            40.0
        },
        |_| iced::widget::space().height(40).into(),
    )
    .metrics(metrics)
    .into()
}

/// The scroll offset of the message list of `frame`.
fn list_scroll(harness: &mut Harness, frame: &mut headless::Frame<'_, ()>) -> f32 {
    struct Offset(Option<f32>);
    impl iced::advanced::widget::Operation for Offset {
        fn traverse(
            &mut self,
            operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation),
        ) {
            operate(self);
        }
        fn scrollable(
            &mut self,
            id: Option<&iced::widget::Id>,
            _bounds: Rectangle,
            _content_bounds: Rectangle,
            translation: iced::Vector,
            _state: &mut dyn iced::advanced::widget::operation::Scrollable,
        ) {
            if id
                == Some(&iced::widget::Id::new(
                    flaxative_ui::widgets::message_list::ID,
                ))
            {
                self.0 = Some(translation.y);
            }
        }
    }
    let mut offset = Offset(None);
    harness.operate_with(frame, &mut offset);
    offset.0.expect("the message list")
}

/// #418: "Mark as read" of the new-messages bar takes a scrolled-up list to its end when
/// the newest messages are loaded (the original's `scrollSetToBottom`): the view bumps
/// the list's `to_end` ticket, and the list goes to its end once per ticket.
#[test]
fn mark_as_read_takes_a_scrolled_up_list_to_its_end() {
    let records: Vec<MessageRecord> = (0..50)
        .map(|n| record(message(NEW + n, ADA, "2026-11-10T09:01:00Z", "hi")))
        .collect();
    let measured = Rc::new(Cell::new(0));
    let list_at = |ticket: u64| -> flaxative_ui::Element<'_, ()> {
        let items = records
            .iter()
            .map(|record| MessageListItem::Message {
                record,
                grouped_with_previous: false,
                highlighted: false,
            })
            .collect();
        let counter = Rc::clone(&measured);
        MessageList::new(
            items,
            move |_, _| {
                counter.set(counter.get() + 1);
                40.0
            },
            |_| iced::widget::space().height(40).into(),
        )
        .to_end(ticket)
        .into()
    };
    let mut harness = Harness::new();
    let mut frame = harness.frame(list_at(0));
    let end = list_scroll(&mut harness, &mut frame);
    assert!(end > 600.0, "{end}");
    // A page up: the list leaves its end, and stays there.
    harness.operate_with(
        &mut frame,
        &mut keybinds::scroll_page::<()>(flaxative_core::Dir::Previous),
    );
    let mut frame = harness.frame_after(list_at(0), frame.into_tree());
    let up = list_scroll(&mut harness, &mut frame);
    assert!(up < end - 100.0, "{up} {end}");
    // Asked to go to the end: there.
    let mut frame = harness.frame_after(list_at(1), frame.into_tree());
    assert!((list_scroll(&mut harness, &mut frame) - end).abs() < 0.5);
    // The same ticket again does not hold it there once the user scrolls.
    harness.operate_with(
        &mut frame,
        &mut keybinds::scroll_page::<()>(flaxative_core::Dir::Previous),
    );
    let mut frame = harness.frame_after(list_at(1), frame.into_tree());
    assert!(list_scroll(&mut harness, &mut frame) < end - 100.0);

    // The bar's "Mark as read" with the newest messages loaded asks for the end.
    let app = app(vec![hello()]);
    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(&mut state, messages::Message::MarkRead, &app);
    assert!(
        matches!(actions.as_slice(), [UserAction::MarkRead(_)]),
        "{actions:?}"
    );
    assert_eq!(state.to_end(), 1);
}

#[test]
fn changing_a_metric_invalidates_cached_heights_once() {
    let records: Vec<MessageRecord> = (0..5)
        .map(|n| record(message(NEW + n, ADA, "2026-11-10T09:01:00Z", "hi")))
        .collect();
    let measured = Rc::new(Cell::new(0));
    let mut harness = Harness::new();

    let frame = harness.frame(list(&records, 1, &measured));
    assert_eq!(measured.get(), 5, "every row estimated once");
    let frame = harness.frame_after(list(&records, 1, &measured), frame.into_tree());
    assert_eq!(measured.get(), 5, "the same metrics: the heights are kept");

    // A display setting changed: every row is measured again, once.
    let frame = harness.frame_after(list(&records, 2, &measured), frame.into_tree());
    assert_eq!(measured.get(), 10);
    let frame = harness.frame_after(list(&records, 2, &measured), frame.into_tree());
    assert_eq!(measured.get(), 10, "not per frame");
    drop(frame);

    // What changes the metrics: each display setting and the time formats.
    let mut app = app(vec![hello()]);
    let mut seen = vec![message_row::layout_metrics(&app)];
    let mut changed = |app: &App| {
        let metrics = message_row::layout_metrics(app);
        assert!(!seen.contains(&metrics), "a new value");
        seen.push(metrics);
    };
    appearance(&mut app, AppearanceAction::SetFontSize(20.0));
    changed(&app);
    appearance(&mut app, AppearanceAction::SetGroupSpacing(8.0));
    changed(&app);
    dense(&mut app);
    changed(&app);
    settings(
        &mut app,
        SettingsAction::WritePrefs(vec![PrefsChange::ShowUserAvatarsInCompactMode(true)]),
    );
    changed(&app);
    time_format(&mut app, TimeFormat::TwentyFourHour, TimestampFormat::Auto);
    changed(&app);
    // The zoom is the window's scale factor, not a metric of the list.
    let before = message_row::layout_metrics(&app);
    appearance(&mut app, AppearanceAction::ZoomIn);
    assert_eq!(message_row::layout_metrics(&app), before);
}

#[test]
fn zoom_keys_step_and_reset() {
    let main = Context {
        main: true,
        ..Context::default()
    };
    let ctrl = |c: char| Chord::new(Key::Char(c)).ctrl();
    assert_eq!(
        keybinds::resolve(ctrl('='), &main),
        Some(Command::Zoom(Zoom::In))
    );
    assert_eq!(
        keybinds::resolve(ctrl('+').shift(), &main),
        Some(Command::Zoom(Zoom::In))
    );
    assert_eq!(
        keybinds::resolve(ctrl('-'), &main),
        Some(Command::Zoom(Zoom::Out))
    );
    assert_eq!(
        keybinds::resolve(ctrl('0'), &main),
        Some(Command::Zoom(Zoom::Reset))
    );
    // With Ctrl, from a text input too (no `editableFocusBehavior`, not
    // `ignoreWhileTyping`).
    for focus in [Focus::Composer, Focus::Input] {
        let context = Context { focus, ..main };
        assert_eq!(
            keybinds::resolve(ctrl('='), &context),
            Some(Command::Zoom(Zoom::In)),
            "{focus:?}"
        );
    }
    // Not over the settings, the switcher or a modal: the original suppresses its `misc`
    // keys while the focus is in a modal dialog (`ModalSuppression.ts`), and its settings
    // and quick switcher are ones.
    for context in [
        Context {
            settings_open: true,
            ..main
        },
        Context {
            switcher_open: true,
            ..main
        },
        Context {
            modal: Some(flaxative_ui::screens::main::Modal::Reactors),
            ..main
        },
    ] {
        assert_eq!(keybinds::resolve(ctrl('='), &context), None, "{context:?}");
    }
    // Without Ctrl, `=` and `0` are typing.
    assert_eq!(keybinds::resolve(Chord::new(Key::Char('0')), &main), None);
    // Hidden from the shortcuts list, as the original (`hideFromDefaults`).
    let listed = flaxative_ui::screens::settings::keybinds::defaults_model();
    assert!(
        !format!("{listed:?}").contains("Zoom"),
        "the zoom keys are not listed"
    );

    // What the keys do: the store's zoom steps, the window's scale factor follows.
    let mut app = app(Vec::new());
    assert_eq!(flaxative_ui::app::scale_factor(&app), 1.0);
    user(&mut app, Zoom::In.action());
    assert_eq!(flaxative_ui::app::scale_factor(&app), 1.1);
    for _ in 0..3 {
        user(&mut app, Zoom::Out.action());
    }
    assert_eq!(flaxative_ui::app::scale_factor(&app), 0.8);
    user(&mut app, Zoom::Reset.action());
    assert_eq!(flaxative_ui::app::scale_factor(&app), 1.0);
    // The bounds: 50 % and 200 %.
    for _ in 0..20 {
        user(&mut app, Zoom::In.action());
    }
    assert_eq!(flaxative_ui::app::scale_factor(&app), 2.0);
    settings(&mut app, SettingsAction::Local(LocalChange::Zoom(20)));
    assert!(flaxative_ui::app::scale_factor(&app) >= 0.5);
}

/// Every site of the chat that writes a time or a date, for `app`.
fn sites(app: &App) -> Vec<(&'static str, String)> {
    let model = messages::model(app, &messages::State::default());
    let row = &model.rows[0];
    let at = datetime!(2026-11-24 14:30 UTC);
    let settings = settings_pages::time_settings(app);
    let names = |_| String::new();
    let colors = |_| None;
    let none = BTreeSet::new();
    let render = RenderCtx {
        resolve_user: &names,
        resolve_channel: &names,
        resolve_role: &names,
        resolve_role_color: &colors,
        revealed_spoilers: &none,
        utc_offset: UtcOffset::UTC,
        now_unix: 0,
        emoji: None,
        animate_emoji: false,
        display: TextDisplay::of(app),
    };
    let stamp = |style: char| {
        let nodes = rich_text::parse_message(&format!("<t:{}:{style}>", at.unix_timestamp()));
        rich_text::spans(&nodes, &render)
            .into_iter()
            .map(|span| span.text)
            .collect::<String>()
    };
    let footer: fluxer_proto::Timestamp =
        serde_json::from_value(json!("2026-11-24T14:30:00Z")).expect("a timestamp");
    let display = embed::display(app, &row_message(app), at.unix_timestamp(), UtcOffset::UTC);
    vec![
        ("row", row.time.clone()),
        ("row tooltip", row.full_date.clone()),
        (
            "edited tooltip",
            row.edited_date.clone().unwrap_or_default(),
        ),
        ("<t:…:t>", stamp('t')),
        ("<t:…:f>", stamp('f')),
        ("<t:…:d>", stamp('d')),
        (
            "embed footer",
            embed::footer_time(&footer, at.unix_timestamp(), UtcOffset::UTC, display.time),
        ),
        (
            "new messages",
            dividers::new_messages_text(3, at, UtcOffset::UTC, settings),
        ),
    ]
}

fn row_message(app: &App) -> Message {
    let records = flaxative_core::selectors::messages::message_list(app, common::GENERAL);
    records
        .iter()
        .find_map(|item| match item {
            MessageListItem::Message { record, .. } => Some(record.message.clone()),
            _ => None,
        })
        .expect("a message")
}

#[test]
fn every_timestamp_site_follows_time_format() {
    let mut edited = message(NEW, ADA, "2026-11-24T14:30:00Z", "hi");
    edited.edited_timestamp = Some(edited.timestamp);
    let mut app = app(vec![edited]);

    // Auto: twelve-hour, month first, everywhere (the original's `en-US`; spec §7.4).
    assert_eq!(
        sites(&app),
        [
            ("row", "2:30 PM".to_owned()),
            ("row tooltip", "24 November 2026 2:30 PM".to_owned()),
            ("edited tooltip", "24 November 2026 2:30 PM".to_owned()),
            ("<t:…:t>", "2:30 PM".to_owned()),
            ("<t:…:f>", "November 24, 2026 at 2:30 PM".to_owned()),
            ("<t:…:d>", "11/24/2026".to_owned()),
            ("embed footer", "Today at 2:30 PM".to_owned()),
            (
                "new messages",
                "3 new messages since 11/24/26, 2:30 PM".to_owned()
            ),
        ]
    );

    time_format(&mut app, TimeFormat::TwentyFourHour, TimestampFormat::Auto);
    assert_eq!(
        sites(&app),
        [
            ("row", "14:30".to_owned()),
            ("row tooltip", "24 November 2026 14:30".to_owned()),
            ("edited tooltip", "24 November 2026 14:30".to_owned()),
            ("<t:…:t>", "14:30".to_owned()),
            ("<t:…:f>", "November 24, 2026 at 14:30".to_owned()),
            ("<t:…:d>", "11/24/2026".to_owned()),
            ("embed footer", "Today at 14:30".to_owned()),
            (
                "new messages",
                "3 new messages since 11/24/26, 14:30".to_owned()
            ),
        ]
    );

    // ISO 8601 dates make Auto twenty-four-hour (`resolveHour12`).
    time_format(&mut app, TimeFormat::Auto, TimestampFormat::Iso8601);
    let iso = sites(&app);
    assert_eq!(iso[0], ("row", "14:30".to_owned()));
    assert_eq!(iso[5], ("<t:…:d>", "2026-11-24".to_owned()));

    // An explicit twelve-hour clock.
    time_format(&mut app, TimeFormat::TwelveHour, TimestampFormat::Auto);
    assert_eq!(sites(&app)[0], ("row", "2:30 PM".to_owned()));

    // A `<t:…>` the client cannot show stays its number.
    let render_far = {
        let nodes = rich_text::parse_message("<t:8640000000000:t>");
        let names = |_| String::new();
        let colors = |_| None;
        let none = BTreeSet::new();
        let render = RenderCtx {
            resolve_user: &names,
            resolve_channel: &names,
            resolve_role: &names,
            resolve_role_color: &colors,
            revealed_spoilers: &none,
            utc_offset: UtcOffset::UTC,
            now_unix: 0,
            emoji: None,
            animate_emoji: false,
            display: TextDisplay::of(&app),
        };
        rich_text::spans(&nodes, &render)
            .into_iter()
            .map(|span| span.text)
            .collect::<String>()
    };
    assert_eq!(render_far, "8640000000000");
}

#[test]
fn dividers_follow_date_format() {
    let mut app = app(vec![hello()]);
    let at = datetime!(2026-11-24 14:30 UTC);
    let bar = |app: &App| {
        dividers::new_messages_text(1, at, UtcOffset::UTC, settings_pages::time_settings(app))
    };
    assert_eq!(bar(&app), "1 new message since 11/24/26, 2:30 PM");
    for (format, text) in [
        (
            TimestampFormat::DayMonthYear,
            "1 new message since 24/11/2026 2:30 PM",
        ),
        (
            TimestampFormat::MonthDayYear,
            "1 new message since 11/24/2026 2:30 PM",
        ),
        (
            TimestampFormat::Iso8601,
            "1 new message since 2026-11-24 14:30",
        ),
    ] {
        time_format(&mut app, TimeFormat::Auto, format);
        assert_eq!(bar(&app), text, "{format:?}");
        // The day separator keeps its own long date, which follows no setting (the
        // original's divider does not either).
        assert_eq!(
            day_separator::label(date!(2026 - 11 - 24)),
            "24 November 2026"
        );
    }
    // Both settings at once.
    time_format(
        &mut app,
        TimeFormat::TwentyFourHour,
        TimestampFormat::DayMonthYear,
    );
    assert_eq!(bar(&app), "1 new message since 24/11/2026 14:30");
}
