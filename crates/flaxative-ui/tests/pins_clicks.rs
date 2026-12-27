//! What answers a click around pinned messages (#848), through iced's widget protocol with
//! the software renderer on the main screen: no window, no GPU.
//!
//! The targets, as the original has them (`ChannelPinsContent.tsx`, `PinSystemMessage.tsx`,
//! `MessageNavigator.goToMessage`): in the pins popout, "Jump" closes the popout and brings
//! the message to the middle of its channel, lit up; the link and the author of a pin answer
//! as in the channel; a right click opens the message's menu; the X unpins (after a
//! confirm); a click elsewhere on the card does nothing and keeps the popout open. The pin
//! system message "charlie pinned a message to this channel. See all pinned messages." jumps
//! with "a message" and opens the pins with "all pinned messages". Each in a channel, a DM, a
//! group DM, a thread and a forum post open in the side panel (where the jump stays in the
//! panel), and the channel's pins with a thread open beside it. A jump to a pin that is not
//! loaded loads the history around it first.
//!
//! #849: a pin that is not loaded has its menu and its picture opens in the lightbox; a pin's
//! spoilers are revealed by a click; search results, bookmarks and recent mentions answer as
//! their message does in its channel (results also with their menu and a jump on a click
//! elsewhere; the inbox has no menu, `readonlyBehaviorOverrides`), in the selected channel,
//! another channel, a DM and a thread or forum post open in the side panel; a right click
//! on a message of the thread side panel opens a menu that is drawn.

use flaxative_core::chat::navigation;
use flaxative_core::{ApiRequest, ApiResult, App, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, forum, messages, threads};
use fluxer_proto::models::PinsPage;
use fluxer_proto::{Message, Snowflake};
use iced::advanced::widget::Tree;
use iced::{Event, Point, Rectangle, Size, mouse};
use serde_json::json;

mod common;
use common::{
    ADA, CHARLIE, DM_ADA, GENERAL, GROUP_DM, GUILD, IDEAS, forum_app, textchat_app, user,
};

mod headless;
use headless::Harness;

/// A window wide enough for the rail, the channel list, the channel and the side panel.
const WINDOW: Size = Size::new(1600.0, 900.0);
/// "Release checklist", a thread of #general the user joined.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// "Keyboard shortcut to jump to unread", a post of the "ideas" forum.
const POST: Snowflake = Snowflake(1_553_959_083_072_028_683);

/// Every case's history: [`COUNT`] messages by ada, oldest first, the one at [`PINNED`]
/// pinned, then the pin system message about it.
const FIRST: u64 = 1_554_260_100_000_000_000;
const COUNT: u64 = 120;
const PINNED: u64 = 60;
const NOTICE: u64 = FIRST + 500;
const LINK: &str = "https://example.com/release-plan";

const fn target() -> Snowflake {
    Snowflake(FIRST + PINNED)
}

fn message(channel: Snowflake, index: u64) -> Message {
    let pinned = index == PINNED;
    serde_json::from_value(json!({
        "id": (FIRST + index).to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        // The pin is a link alone: a click on its first line is a click on the link.
        "content": if pinned { LINK.to_owned() } else { format!("filler {index}") },
        "timestamp": "2026-11-11T14:00:00.000Z",
        "pinned": pinned,
    }))
    .expect("message")
}

/// "charlie pinned a message to this channel. See all pinned messages."
fn notice(channel: Snowflake) -> Message {
    serde_json::from_value(json!({
        "id": NOTICE.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": CHARLIE.to_string(), "username": "charlie", "discriminator": "0000"},
        "type": 6,
        "content": "",
        "timestamp": "2026-11-11T15:00:00.000Z",
        "message_reference": {
            "channel_id": channel.to_string(),
            "message_id": target().to_string(),
            "type": 0,
        },
    }))
    .expect("pin system message")
}

/// The newest page of `channel`: its history from message `from` on, then the notice.
fn load(app: &mut App, channel: Snowflake, from: u64) {
    let mut items: Vec<Message> = (from..COUNT).map(|index| message(channel, index)).collect();
    items.push(notice(channel));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items: items.into_iter().rev().collect(),
    }));
}

/// The pins of `channel` answered: the one pin.
fn answer_pins(app: &mut App, channel: Snowflake) {
    let page: PinsPage = serde_json::from_value(json!({
        "items": [{
            "message": serde_json::to_value(message(channel, PINNED)).expect("json"),
            "pinned_at": "2026-11-12T09:41:00.000Z",
        }],
        "has_more": false,
    }))
    .expect("pins page");
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: channel,
        before: None,
        page,
    }));
}

/// Which message view shows the pin's channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    /// The selected channel's.
    Main,
    /// The thread side panel's.
    Panel,
}

#[derive(Clone)]
struct Case {
    name: &'static str,
    app: App,
    /// The channel of the pin.
    channel: Snowflake,
    view: View,
}

fn in_channel(name: &'static str, guild: Option<Snowflake>, channel: Snowflake) -> Case {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(guild));
    user(&mut app, UserAction::SelectChannel(channel));
    load(&mut app, channel, 0);
    Case {
        name,
        app,
        channel,
        view: View::Main,
    }
}

fn in_thread_panel() -> Case {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(&mut app, UserAction::OpenThread(THREAD));
    load(&mut app, THREAD, 0);
    Case {
        name: "thread in the side panel",
        app,
        channel: THREAD,
        view: View::Panel,
    }
}

fn in_post_panel() -> Case {
    let mut app = forum_app(IDEAS);
    let open = forum::update(
        &mut forum::State::default(),
        forum::Message::Open(POST),
        &app,
    );
    for action in open {
        user(&mut app, action);
    }
    assert_eq!(
        app.chat.threads.open_panel,
        Some(POST),
        "the post is in the panel"
    );
    load(&mut app, POST, 0);
    Case {
        name: "forum post in the side panel",
        app,
        channel: POST,
        view: View::Panel,
    }
}

/// #general's pins with a thread open in the side panel beside it (#779 placed the popout).
fn beside_thread_panel() -> Case {
    let mut case = in_channel("channel, a thread panel open", Some(GUILD), GENERAL);
    user(&mut case.app, UserAction::OpenThread(THREAD));
    case
}

fn cases() -> Vec<Case> {
    vec![
        in_channel("channel", Some(GUILD), GENERAL),
        in_channel("DM", None, DM_ADA),
        in_channel("group DM", None, GROUP_DM),
        in_thread_panel(),
        in_post_panel(),
        beside_thread_panel(),
    ]
}

/// The messages a list reports showing.
fn visible_rows(message: &main::Message) -> Option<(View, Vec<Snowflake>)> {
    match message {
        main::Message::Messages(messages::Message::VisibleRows(ids)) => {
            Some((View::Main, ids.clone()))
        }
        main::Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
            messages::Message::VisibleRows(ids),
        ))) => Some((View::Panel, ids.clone())),
        _ => None,
    }
}

/// The main screen, frame after frame, as the window runs it: the widget tree is kept, and
/// what the widgets publish goes through `main::update` to the store.
struct Screen {
    harness: Harness,
    tree: Option<Tree>,
    local: Local,
    app: App,
    /// What the store asked for since the screen was made.
    effects: Vec<Effect>,
    /// What each message list last reported showing.
    visible: Vec<(View, Vec<Snowflake>)>,
}

impl Screen {
    fn new(app: App) -> Self {
        let mut local = Local::default();
        local.account.messages.sync(&app);
        local.account.threads.sync(&app, &local.account.messages);
        Self {
            harness: Harness::sized(WINDOW),
            tree: None,
            local,
            app,
            effects: Vec::new(),
            visible: Vec::new(),
        }
    }

    /// One frame with `events` delivered at `at`: the texts it shows, and what the store
    /// was told.
    fn frame(
        &mut self,
        at: Point,
        events: &[Event],
    ) -> (Vec<(String, Rectangle)>, Vec<UserAction>) {
        let model = main::model(&self.app);
        let (placed, published) = {
            let view = main::view(
                &model,
                &main::RailModel::solo(&self.app),
                &self.local,
                &self.app,
            );
            let mut frame = match self.tree.take() {
                Some(tree) => self.harness.frame_after(view, tree),
                None => self.harness.frame(view),
            };
            let mut published = Vec::new();
            for event in events {
                published.extend(self.harness.event(&mut frame, at, event));
            }
            let placed = self.harness.placed(&mut frame);
            self.tree = Some(frame.into_tree());
            (placed, published)
        };
        let mut actions = Vec::new();
        for message in published {
            if let Some((view, ids)) = visible_rows(&message) {
                self.visible.retain(|(seen, _)| *seen != view);
                self.visible.push((view, ids));
            }
            actions.extend(main::update(&mut self.local, message, &self.app));
        }
        for action in &actions {
            self.apply(CoreEvent::User(action.clone()));
        }
        (placed, actions)
    }

    fn apply(&mut self, event: CoreEvent) {
        self.effects.extend(self.app.apply(event));
        self.local.account.messages.sync(&self.app);
        self.local
            .account
            .threads
            .sync(&self.app, &self.local.account.messages);
    }

    /// The texts of a frame.
    fn texts(&mut self) -> Vec<(String, Rectangle)> {
        self.frame(Point::ORIGIN, &[]).0
    }

    /// A click of `button` at `at`, the pointer moved there first.
    fn click(&mut self, at: Point, button: mouse::Button) -> Vec<UserAction> {
        let events = [
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            Event::Mouse(mouse::Event::ButtonPressed(button)),
            Event::Mouse(mouse::Event::ButtonReleased(button)),
        ];
        // Resting on an author asks for their profile ahead (#218): not what a click does.
        self.frame(at, &events)
            .1
            .into_iter()
            .filter(|action| !matches!(action, UserAction::HoverProfile { .. }))
            .collect()
    }

    /// The pointer resting at `at` for a frame.
    fn hover(&mut self, at: Point) {
        self.frame(
            at,
            &[Event::Mouse(mouse::Event::CursorMoved { position: at })],
        );
    }

    /// A few drawn frames: the lists settle and report what shows.
    fn settle(&mut self) {
        for _ in 0..3 {
            let redraw = Event::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            ));
            self.frame(Point::ORIGIN, &[redraw]);
        }
    }

    /// What the list of `view` shows.
    fn showing(&self, view: View) -> Vec<Snowflake> {
        self.visible
            .iter()
            .find(|(seen, _)| *seen == view)
            .map(|(_, ids)| ids.clone())
            .unwrap_or_default()
    }

    /// Where `label` is drawn: the one furthest right (`last`) or left.
    fn find(&mut self, label: &str, last: bool) -> Option<Rectangle> {
        let mut found: Vec<Rectangle> = self
            .texts()
            .into_iter()
            .filter(|(text, _)| text == label)
            .map(|(_, bounds)| bounds)
            .collect();
        found.sort_by(|a, b| a.x.total_cmp(&b.x));
        if last {
            found.pop()
        } else {
            found.first().copied()
        }
    }
}

/// `actions` are `expected` (the store's actions are compared as they print).
#[track_caller]
fn same(actions: &[UserAction], expected: &[UserAction], what: &str) {
    assert_eq!(format!("{actions:?}"), format!("{expected:?}"), "{what}");
}

fn center(rect: Rectangle) -> Point {
    Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

/// The pin's card in the open popout: its "Jump" and its author's name.
fn pin_card(screen: &mut Screen, case: &str) -> (Rectangle, Rectangle) {
    let texts = screen.texts();
    let title = texts
        .iter()
        .find(|(text, _)| text == "Pinned messages")
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{case}: the pins popout is open"));
    let jump = texts
        .iter()
        .find(|(text, bounds)| text == "Jump" && bounds.y > title.y)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{case}: the pin has its Jump"));
    let author = texts
        .iter()
        .find(|(text, bounds)| {
            text == "ada"
                && bounds.x >= title.x - 24.0
                && bounds.x < jump.x
                && (bounds.y - jump.y).abs() < 40.0
        })
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{case}: the pin shows its author"));
    (jump, author)
}

/// The message jumped to shows in the list of `view`, lit up, the popout closed, away from
/// both ends of the history (the middle of 121 messages).
fn assert_jumped(screen: &mut Screen, case: &Case, from: &str) {
    screen.settle();
    let showing = screen.showing(case.view);
    let name = case.name;
    assert!(
        showing.contains(&target()),
        "{name}: {from} brings the pin into the {:?} list: {showing:?}",
        case.view
    );
    assert!(
        !showing.contains(&Snowflake(NOTICE)) && !showing.contains(&Snowflake(FIRST)),
        "{name}: {from} leaves the list in the middle of the history: {showing:?}"
    );
    assert!(
        navigation::is_highlighted(&screen.app, case.channel, target()),
        "{name}: {from} lights the pin up"
    );
    assert_eq!(
        screen.app.chat.pins.open, None,
        "{name}: {from} closes the popout"
    );
}

/// "all pinned messages" of the pin system message opens the pins popout.
fn open_pins_from_notice(screen: &mut Screen, case: &Case) {
    let all = screen
        .find("all pinned messages", case.view == View::Panel)
        .unwrap_or_else(|| panic!("{}: the pin system message shows", case.name));
    let actions = screen.click(center(all), mouse::Button::Left);
    assert!(
        format!("{actions:?}").contains(&format!("{:?}", UserAction::OpenPins(case.channel))),
        "{}: \"all pinned messages\" opens the pins: {actions:?}",
        case.name
    );
    assert_eq!(
        screen.app.chat.pins.open,
        Some(case.channel),
        "{}",
        case.name
    );
    answer_pins(&mut screen.app, case.channel);
}

#[test]
fn pin_system_message_links_answer() {
    for case in cases() {
        let name = case.name;
        // "all pinned messages" opens the popout (the screen's own pins of the channel).
        let mut screen = Screen::new(case.app.clone());
        screen.settle();
        assert!(
            screen.showing(case.view).contains(&Snowflake(NOTICE)),
            "{name}: the list starts at its end, on the notice"
        );
        open_pins_from_notice(&mut screen, &case);
        let (jump, _) = pin_card(&mut screen, name);
        assert!(jump.width > 0.0, "{name}: the popout shows the pin");

        // "a message" jumps to the pin, in the view that shows it.
        let mut screen = Screen::new(case.app.clone());
        let selected = screen.app.ui.selected_channel;
        let link = screen
            .find("a message", case.view == View::Panel)
            .unwrap_or_else(|| panic!("{name}: the pin system message shows"));
        let actions = screen.click(center(link), mouse::Button::Left);
        same(
            &actions,
            &[UserAction::JumpToMessage {
                channel_id: case.channel,
                message_id: target(),
            }],
            &format!("{name}: \"a message\" jumps to the pin"),
        );
        assert_eq!(
            screen.app.ui.selected_channel, selected,
            "{name}: no other channel opens"
        );
        assert_jumped(&mut screen, &case, "\"a message\"");
    }
}

#[test]
fn pins_popout_jump_brings_the_pin_into_view() {
    for case in cases() {
        let name = case.name;
        let mut screen = Screen::new(case.app.clone());
        let selected = screen.app.ui.selected_channel;
        let panel = screen.app.chat.threads.open_panel;
        screen.settle();
        screen.apply(CoreEvent::User(UserAction::OpenPins(case.channel)));
        answer_pins(&mut screen.app, case.channel);
        let (jump, _) = pin_card(&mut screen, name);
        let actions = screen.click(center(jump), mouse::Button::Left);
        same(
            &actions,
            &[
                UserAction::ClosePins,
                UserAction::JumpToMessage {
                    channel_id: case.channel,
                    message_id: target(),
                },
            ],
            &format!("{name}: Jump closes the popout and jumps, in the view the pin is shown in"),
        );
        assert_eq!(
            screen.app.ui.selected_channel, selected,
            "{name}: no other channel opens"
        );
        assert_eq!(
            screen.app.chat.threads.open_panel, panel,
            "{name}: the panel stays"
        );
        assert_jumped(&mut screen, &case, "Jump");
    }
}

#[test]
fn pins_popout_pin_answers_like_its_message() {
    for case in cases() {
        let name = case.name;
        let mut screen = Screen::new(case.app.clone());
        screen.apply(CoreEvent::User(UserAction::OpenPins(case.channel)));
        answer_pins(&mut screen.app, case.channel);
        let (jump, author) = pin_card(&mut screen, name);

        // A click on the card away from its link, name and buttons: nothing, the popout
        // stays (the backdrop under it used to take the click and close it).
        let blank = Point::new(author.x + 160.0, author.y - 6.0);
        let actions = screen.click(blank, mouse::Button::Left);
        same(
            &actions,
            &Vec::new(),
            &format!("{name}: a click on the card is the card's"),
        );
        assert_eq!(
            screen.app.chat.pins.open,
            Some(case.channel),
            "{name}: the popout stays"
        );

        // The link: opened as in the channel, through the external link warning.
        let link = Point::new(author.x + 40.0, author.y + author.height + 10.0);
        let actions = screen.click(link, mouse::Button::Left);
        same(
            &actions,
            &[UserAction::OpenExternal {
                url: LINK.to_owned(),
            }],
            &format!("{name}: the pin's link opens"),
        );
        screen.apply(CoreEvent::User(UserAction::CancelExternal));

        // The author's name: their profile.
        let actions = screen.click(center(author), mouse::Button::Left);
        assert!(
            matches!(
                actions.as_slice(),
                [UserAction::OpenProfile { user_id, .. }] if *user_id == Snowflake(ADA)
            ),
            "{name}: the pin's author opens their profile: {actions:?}"
        );
        screen.apply(CoreEvent::User(UserAction::CloseProfile));

        // A right click: the message's menu, over the popout.
        screen.click(link, mouse::Button::Right);
        let menu = screen.local.account.messages.actions.menu.as_ref();
        assert!(
            menu.is_some_and(|menu| menu.channel_id == case.channel && menu.message_id == target()),
            "{name}: a right click opens the pin's message menu"
        );
        assert!(
            screen.find("Copy text", false).is_some(),
            "{name}: the menu is drawn"
        );
        screen.click(Point::new(5.0, 5.0), mouse::Button::Left);
        assert!(
            screen.local.account.messages.actions.menu.is_none(),
            "{name}: the menu closes"
        );
        assert_eq!(
            screen.app.chat.pins.open,
            Some(case.channel),
            "{name}: the popout stays"
        );

        // The X, shown while the card is hovered: "Unpin message", confirmed first.
        screen.hover(center(author));
        let unpin = Point::new(jump.x + jump.width + 24.0, jump.y + jump.height / 2.0);
        let actions = screen.click(unpin, mouse::Button::Left);
        same(
            &actions,
            &[UserAction::PinMessage {
                channel_id: case.channel,
                message_id: target(),
                pin: false,
                confirmed: false,
            }],
            &format!("{name}: the X unpins"),
        );
    }
}

/// A pin far back in the history: Jump loads the messages around it, then brings it into
/// view (the original's `jumpToMessage` with a page `around` it).
#[test]
fn pins_popout_jump_to_a_pin_not_loaded() {
    for mut case in [
        in_channel("channel", Some(GUILD), GENERAL),
        in_thread_panel(),
    ] {
        let name = case.name;
        // Only the newest 50 are loaded: the pin is not.
        case.app.messages.by_channel.remove(&case.channel);
        load(&mut case.app, case.channel, COUNT - 49);
        let mut screen = Screen::new(case.app.clone());
        screen.settle();
        screen.apply(CoreEvent::User(UserAction::OpenPins(case.channel)));
        answer_pins(&mut screen.app, case.channel);
        let (jump, _) = pin_card(&mut screen, name);
        screen.effects.clear();
        screen.click(center(jump), mouse::Button::Left);
        let asked = screen.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::FetchMessages {
                        channel_id,
                        around: Some(around),
                        ..
                    },
                    ..
                } if *channel_id == case.channel && *around == target()
            )
        });
        assert!(
            asked,
            "{name}: the page around the pin is asked for: {:?}",
            screen.effects
        );
        // The server answers 25 newer and 24 older.
        let around: Vec<Message> = (PINNED - 24..=PINNED + 25)
            .rev()
            .map(|index| message(case.channel, index))
            .collect();
        screen.apply(CoreEvent::Api(ApiResult::MessagesAround {
            channel_id: case.channel,
            around: target(),
            items: around,
        }));
        screen.settle();
        let showing = screen.showing(case.view);
        assert!(
            showing.contains(&target()),
            "{name}: the pin shows once its page is in: {showing:?}"
        );
        assert!(
            !showing.contains(&Snowflake(FIRST + PINNED + 25)),
            "{name}: in the middle, not at the end of the page: {showing:?}"
        );
        assert!(
            navigation::is_highlighted(&screen.app, case.channel, target()),
            "{name}"
        );
    }
}

/// The list itself: a jump brings its row to the middle (`reveal_offset` from the top), once
/// per jump; the user's scroll after it stays; another jump to the same message brings it
/// back.
#[test]
fn message_list_reveals_a_jump_once_per_ticket() {
    use flaxative_core::selectors::MessageListItem;
    use flaxative_core::{MessageRecord, MessageState};
    use flaxative_ui::widgets::message_list::{MessageList, reveal_offset};

    const ROW: f32 = 40.0;
    let records: Vec<MessageRecord> = (0..100)
        .map(|index| MessageRecord {
            message: message(GENERAL, index),
            state: MessageState::Sent,
        })
        .collect();
    let list = |reveal: Option<(Snowflake, u64)>| -> flaxative_ui::Element<'_, Vec<Snowflake>> {
        let items = records
            .iter()
            .map(|record| MessageListItem::Message {
                record,
                grouped_with_previous: false,
                highlighted: false,
            })
            .collect();
        MessageList::new(
            items,
            |_, _| ROW,
            |_| iced::widget::space().height(ROW).width(iced::Fill).into(),
        )
        .key(Some(GENERAL))
        .reveal(reveal)
        .on_visible(|ids| ids)
        .into()
    };
    let mut harness = Harness::new();
    let viewport = headless::SIZE.height;
    // The rows that show after a frame with `reveal`, and the tree for the next.
    let mut shown = |tree: Option<Tree>, reveal, scroll: Option<f32>| {
        let mut frame = match tree {
            Some(tree) => harness.frame_after(list(reveal), tree),
            None => harness.frame(list(reveal)),
        };
        if let Some(lines) = scroll {
            harness.event(
                &mut frame,
                Point::new(100.0, 100.0),
                &Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Pixels { x: 0.0, y: lines },
                }),
            );
        }
        let redraw = Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        ));
        let ids = harness
            .event(&mut frame, Point::ORIGIN, &redraw)
            .pop()
            .unwrap_or_default();
        (ids, frame.into_tree())
    };
    let first_shown = |ids: &[Snowflake]| ids.first().map(|id| id.0 - FIRST);

    // At its end, as it opens.
    let (ids, tree) = shown(None, None, None);
    assert_eq!(
        ids.last(),
        Some(&Snowflake(FIRST + 99)),
        "the list opens at its end"
    );

    // A jump to message 50: its top `reveal_offset` down, so the rows above it show.
    let jump = (Snowflake(FIRST + 50), 1);
    let (ids, tree) = shown(Some(tree), Some(jump), None);
    let above = reveal_offset(ROW, viewport) / ROW;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a row count"
    )]
    let expected = 50 - above.ceil() as u64;
    assert_eq!(
        first_shown(&ids),
        Some(expected),
        "message 50 in the middle: {ids:?}"
    );
    assert!(
        (reveal_offset(ROW, viewport) - ((viewport - ROW) / 2.0 + 8.0)).abs() < 0.01,
        "centred, 8 px lower (`CENTRE_ALIGNMENT_LIFT`)"
    );

    // The user scrolls down; the same jump does not pull the list back.
    let (ids, tree) = shown(Some(tree), Some(jump), Some(-400.0));
    let scrolled = first_shown(&ids);
    assert!(
        scrolled > Some(expected),
        "the scroll moved the list: {ids:?}"
    );
    // (The list reports what shows only when it changes: nothing is reported.)
    let (ids, tree) = shown(Some(tree), Some(jump), None);
    assert_eq!(ids, Vec::new(), "the jump is not repeated, the list stays");

    // Another jump to the same message brings it back.
    let (ids, _) = shown(Some(tree), Some((jump.0, 2)), None);
    assert_eq!(
        first_shown(&ids),
        Some(expected),
        "a new jump brings it back: {ids:?}"
    );
}

/// #announcements, a channel of the guild that is not open.
const ELSEWHERE: Snowflake = Snowflake(1_554_245_923_565_993_987);
/// A card's message (a search result, a bookmark), not in any loaded history.
const CARD: Snowflake = Snowflake(FIRST + 1_000);
/// The link hidden in the card's spoiler.
const SECRET: &str = "https://example.com/secret";

/// A message with a link on its first line, a link in a spoiler on its second, and a
/// picture (behind a spoiler when `spoiler`).
fn rich(channel: Snowflake, id: Snowflake, spoiler: bool) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": format!("{LINK}\n||{SECRET}||"),
        "timestamp": "2026-11-11T14:00:00.000Z",
        "pinned": true,
        "attachments": [{
            "id": (id.0 + 1).to_string(),
            "filename": "plan.png",
            "size": 1000,
            "url": "https://cdn.example.com/plan.png",
            "proxy_url": "https://media.example.com/plan.png",
            "width": 400,
            "height": 200,
            "content_type": "image/png",
            "flags": if spoiler { 8 } else { 0 },
        }],
    }))
    .expect("message")
}

/// The search results panel open on one result, `message`.
fn open_search(screen: &mut Screen, message: Message) {
    use flaxative_core::chat::SearchAction;
    use fluxer_proto::models::{SearchResponse, SearchResults};
    screen.apply(CoreEvent::User(UserAction::Search(SearchAction::Edit(
        "plan".to_owned(),
    ))));
    screen.apply(CoreEvent::User(UserAction::Search(SearchAction::Submit)));
    let results: SearchResults = serde_json::from_value(json!({
        "messages": [serde_json::to_value(message).expect("json")],
        "channels": [],
        "total": 1,
        "hits_per_page": 25,
        "page": 1,
    }))
    .expect("search results");
    let id = screen.app.chat.search.loading.expect("a search on its way");
    screen.apply(CoreEvent::Api(ApiResult::SearchResults {
        id,
        response: Box::new(SearchResponse::Results(results)),
    }));
}

/// The inbox open on its bookmarks: one, `message`.
fn open_bookmarks(screen: &mut Screen, message: Message) {
    use flaxative_core::chat::InboxTab;
    use fluxer_proto::models::SavedMessage;
    screen.apply(CoreEvent::User(UserAction::OpenInbox(InboxTab::Bookmarks)));
    let saved: SavedMessage = serde_json::from_value(json!({
        "id": message.id.to_string(),
        "channel_id": message.channel_id.to_string(),
        "message_id": message.id.to_string(),
        "status": "available",
        "message": serde_json::to_value(&message).expect("json"),
    }))
    .expect("bookmark");
    screen.apply(CoreEvent::Api(ApiResult::SavedMessages {
        id: screen.app.chat.inbox.loading.expect("a request"),
        items: vec![saved],
    }));
}

/// The mentions tab of the inbox: one mention, `message`.
fn open_mentions(screen: &mut Screen, message: Message) {
    use flaxative_core::chat::InboxTab;
    screen.apply(CoreEvent::User(UserAction::OpenInbox(InboxTab::Mentions)));
    screen.apply(CoreEvent::Api(ApiResult::RecentMentions(vec![message])));
}

/// The pins of `channel` answered with `message` alone.
fn answer_pin(screen: &mut Screen, channel: Snowflake, message: &Message) {
    let page: PinsPage = serde_json::from_value(json!({
        "items": [{
            "message": serde_json::to_value(message).expect("json"),
            "pinned_at": "2026-11-12T09:41:00.000Z",
        }],
        "has_more": false,
    }))
    .expect("pins page");
    screen.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: channel,
        before: None,
        page,
    }));
}

/// Where to click on a card: found from its author's name, left of its "Jump".
#[derive(Clone, Copy, Debug)]
struct CardPoints {
    author: Rectangle,
    /// The link alone on the first line.
    link: Point,
    /// The link inside the spoiler of the second line.
    spoiler: Point,
    /// The picture under the text.
    picture: Point,
    /// The header line right of the time: nothing of the card is there.
    blank: Point,
}

fn card_points(screen: &mut Screen, what: &str) -> CardPoints {
    let texts = screen.texts();
    let jump = texts
        .iter()
        .filter(|(text, _)| text == "Jump")
        .map(|(_, bounds)| *bounds)
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap_or_else(|| panic!("{what}: the card has its Jump"));
    let author = texts
        .iter()
        .filter(|(text, bounds)| {
            text == "ada"
                && bounds.x < jump.x
                && bounds.x > jump.x - 500.0
                && (bounds.y - jump.y).abs() < 40.0
        })
        .map(|(_, bounds)| *bounds)
        // Its name is on the line of the Jump (a DM's run is headed by the DM's name, a
        // member list may show the author too).
        .min_by(|a, b| (a.y - jump.y).abs().total_cmp(&(b.y - jump.y).abs()))
        .unwrap_or_else(|| panic!("{what}: the card shows its author"));
    let below = author.y + author.height;
    CardPoints {
        author,
        link: Point::new(author.x + 40.0, below + 10.0),
        spoiler: Point::new(author.x + 40.0, below + 32.0),
        picture: Point::new(author.x + 20.0, below + 90.0),
        blank: Point::new(author.x + 160.0, author.y + author.height / 2.0),
    }
}

/// The guild of `channel` (a thread's is its parent's).
fn guild_of(app: &App, channel: Snowflake) -> Option<Snowflake> {
    app.channels
        .by_id
        .get(&channel)
        .and_then(|channel| channel.guild_id)
}

/// The targets every card answers as its message does in its channel (#849): the link, the
/// author, the link in the spoiler (revealed by a first click, opened by the next) and the
/// picture behind its spoiler (revealed, then opened in the lightbox, which shows it).
fn assert_card_content_answers(screen: &mut Screen, what: &str, channel: Snowflake, id: Snowflake) {
    let at = card_points(screen, what);

    let actions = screen.click(at.link, mouse::Button::Left);
    same(
        &actions,
        &[UserAction::OpenExternal {
            url: LINK.to_owned(),
        }],
        &format!("{what}: the link opens"),
    );
    screen.apply(CoreEvent::User(UserAction::CancelExternal));

    let actions = screen.click(center(at.author), mouse::Button::Left);
    let guild = guild_of(&screen.app, channel);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::OpenProfile { user_id, guild_id, .. }]
                if *user_id == Snowflake(ADA) && *guild_id == guild
        ),
        "{what}: the author opens their profile, in the channel's community: {actions:?}"
    );
    screen.apply(CoreEvent::User(UserAction::CloseProfile));

    let actions = screen.click(at.spoiler, mouse::Button::Left);
    same(&actions, &[], &format!("{what}: the spoiler is revealed"));
    let actions = screen.click(at.spoiler, mouse::Button::Left);
    same(
        &actions,
        &[UserAction::OpenExternal {
            url: SECRET.to_owned(),
        }],
        &format!("{what}: once revealed, the spoiler's link opens"),
    );
    screen.apply(CoreEvent::User(UserAction::CancelExternal));

    let actions = screen.click(at.picture, mouse::Button::Left);
    same(
        &actions,
        &[],
        &format!("{what}: the picture's spoiler is revealed"),
    );
    let actions = screen.click(at.picture, mouse::Button::Left);
    same(
        &actions,
        &[UserAction::OpenMedia {
            channel_id: channel,
            message_id: id,
            index: 0,
        }],
        &format!("{what}: once revealed, the picture opens"),
    );
    assert_lightbox(screen, what, channel, id);
}

/// The lightbox is open on the picture of `id`, and drawn.
fn assert_lightbox(screen: &mut Screen, what: &str, channel: Snowflake, id: Snowflake) {
    use flaxative_ui::screens::main::media_viewer;
    let lightbox = screen.app.chat.media.lightbox;
    assert!(
        lightbox.is_some_and(|open| open.channel_id == channel && open.message_id == id),
        "{what}: the lightbox opens on the picture: {lightbox:?}"
    );
    let viewer = media_viewer::model(&screen.app, media_viewer::channel_policy(&screen.app));
    assert!(
        viewer.is_some_and(|viewer| viewer.filename == "plan.png"),
        "{what}: the lightbox shows the picture"
    );
    screen.apply(CoreEvent::User(UserAction::CloseMedia));
}

/// A right click on the card opens the message's menu, drawn; its "Copy text" copies the
/// message's text (the action finds the message, loaded or not).
fn assert_card_menu(screen: &mut Screen, what: &str, channel: Snowflake, id: Snowflake) {
    let at = card_points(screen, what);
    screen.click(at.link, mouse::Button::Right);
    let menu = screen.local.account.messages.actions.menu.as_ref();
    assert!(
        menu.is_some_and(|menu| menu.channel_id == channel && menu.message_id == id),
        "{what}: a right click opens the message's menu: {menu:?}"
    );
    let copy = screen
        .find("Copy text", false)
        .unwrap_or_else(|| panic!("{what}: the menu is drawn"));
    screen.effects.clear();
    screen.click(center(copy), mouse::Button::Left);
    let copied = screen.effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Clipboard(flaxative_core::chat::ClipboardWrite::Text(text))
                if *text == format!("{LINK}\n||{SECRET}||")
        )
    });
    assert!(
        copied,
        "{what}: \"Copy text\" copies it: {:?}",
        screen.effects
    );
    assert!(
        screen.local.account.messages.actions.menu.is_none(),
        "{what}: the menu closes"
    );
}

/// #849 (1): a pin outside the loaded history has its menu, and its picture opens in the
/// lightbox: both find the message among the pins.
#[test]
fn pin_not_loaded_has_its_menu_and_its_picture_opens() {
    for mut case in cases() {
        let name = case.name;
        case.app.messages.by_channel.remove(&case.channel);
        load(&mut case.app, case.channel, COUNT - 49);
        let mut screen = Screen::new(case.app.clone());
        screen.apply(CoreEvent::User(UserAction::OpenPins(case.channel)));
        answer_pin(
            &mut screen,
            case.channel,
            &rich(case.channel, target(), false),
        );
        assert_card_menu(&mut screen, name, case.channel, target());

        let at = card_points(&mut screen, name);
        let actions = screen.click(at.picture, mouse::Button::Left);
        same(
            &actions,
            &[UserAction::OpenMedia {
                channel_id: case.channel,
                message_id: target(),
                index: 0,
            }],
            &format!("{name}: the picture opens"),
        );
        assert_lightbox(&mut screen, name, case.channel, target());
        assert_eq!(
            screen.app.chat.pins.open,
            Some(case.channel),
            "{name}: the popout stays"
        );
    }
}

/// #863: the menu of a card whose message is not loaded leaves out what needs the loaded
/// message (reply, edit, reactions, mark as unread, create thread); a loaded one has them.
#[test]
fn card_not_loaded_drops_what_needs_the_loaded_message() {
    use flaxative_core::chat::{MessageAction, message_actions};

    let needs_loaded = |action: &MessageAction| {
        matches!(
            action,
            MessageAction::Reply
                | MessageAction::Edit
                | MessageAction::QuickReactions(_)
                | MessageAction::AddReaction
                | MessageAction::MarkUnread
                | MessageAction::CreateThread
        )
    };
    for mut case in cases() {
        let name = case.name;
        let loaded = message_actions(&case.app, case.channel, target(), false);
        let items = |model: &flaxative_core::chat::ActionsModel| -> Vec<MessageAction> {
            model
                .menu
                .iter()
                .flat_map(|group| group.items.iter().map(|item| item.action))
                .collect()
        };
        assert!(
            items(&loaded).iter().any(needs_loaded),
            "{name}: loaded, it has them: {:?}",
            items(&loaded)
        );
        case.app.messages.by_channel.remove(&case.channel);
        load(&mut case.app, case.channel, COUNT - 49);
        let mut screen = Screen::new(case.app.clone());
        screen.apply(CoreEvent::User(UserAction::OpenPins(case.channel)));
        answer_pin(
            &mut screen,
            case.channel,
            &rich(case.channel, target(), false),
        );
        let model = message_actions(&screen.app, case.channel, target(), false);
        let listed = items(&model);
        assert!(
            listed.contains(&MessageAction::CopyText),
            "{name}: {listed:?}"
        );
        assert!(!listed.iter().any(needs_loaded), "{name}: {listed:?}");
        assert!(!model.bar.iter().any(|item| needs_loaded(&item.action)));
    }
}

/// #849 (2): a pin's spoilers are revealed by a click, as in the channel: the text's (its
/// link then opens) and the picture's (it then opens).
#[test]
fn pin_spoilers_reveal() {
    for case in cases() {
        let name = case.name;
        let mut screen = Screen::new(case.app.clone());
        screen.apply(CoreEvent::User(UserAction::OpenPins(case.channel)));
        let pin = rich(case.channel, target(), true);
        // The pin as the popout lists it; the loaded copy of the message gets its picture.
        screen.apply(CoreEvent::Gateway(
            fluxer_proto::GatewayEvent::MessageUpdate(Box::new(
                serde_json::from_value(serde_json::to_value(&pin).expect("json")).expect("update"),
            )),
        ));
        answer_pin(&mut screen, case.channel, &pin);
        assert_card_content_answers(&mut screen, name, case.channel, target());
    }
}

/// Where a search result or an inbox entry is, for #849 (3): the selected channel's, another
/// channel of the community, the open DM's, and the thread or forum post open in the side
/// panel.
fn card_cases() -> Vec<Case> {
    let mut elsewhere = in_channel("another channel", Some(GUILD), GENERAL);
    elsewhere.channel = ELSEWHERE;
    vec![
        in_channel("channel", Some(GUILD), GENERAL),
        elsewhere,
        in_channel("DM", None, DM_ADA),
        in_thread_panel(),
        in_post_panel(),
    ]
}

/// #849 (3): a search result answers as its message does in its channel, a right click
/// opens its menu, and a click elsewhere on it jumps to it (`shouldSearchResultRowJump`).
#[test]
fn search_result_answers_like_its_message() {
    for case in card_cases() {
        let name = case.name;
        let mut screen = Screen::new(case.app.clone());
        open_search(&mut screen, rich(case.channel, CARD, true));
        assert_card_content_answers(&mut screen, name, case.channel, CARD);
        assert_card_menu(&mut screen, name, case.channel, CARD);

        let at = card_points(&mut screen, name);
        let expected = main::search::jump(&screen.app, case.channel, CARD);
        let actions = screen.click(at.blank, mouse::Button::Left);
        same(
            &actions,
            &expected,
            &format!("{name}: a click on the result jumps to it"),
        );
        assert!(
            format!("{actions:?}").contains("JumpToMessage"),
            "{name}: {actions:?}"
        );
    }
}

/// #849 (3): a bookmark or a recent mention answers as its message does in its channel; as
/// in the original (`readonlyBehaviorOverrides`), a right click opens no menu and a click
/// elsewhere on the card does nothing.
#[test]
fn inbox_entry_answers_like_its_message() {
    for case in card_cases() {
        for tab in ["bookmark", "mention"] {
            let name = format!("{}, {tab}", case.name);
            let mut screen = Screen::new(case.app.clone());
            let entry = rich(case.channel, CARD, true);
            if tab == "bookmark" {
                open_bookmarks(&mut screen, entry);
            } else {
                open_mentions(&mut screen, entry);
            }
            assert_card_content_answers(&mut screen, &name, case.channel, CARD);

            let at = card_points(&mut screen, &name);
            let actions = screen.click(at.link, mouse::Button::Right);
            same(&actions, &[], &format!("{name}: no menu"));
            assert!(
                screen.local.account.messages.actions.menu.is_none()
                    && screen.find("Copy text", false).is_none(),
                "{name}: no menu"
            );
            let actions = screen.click(at.blank, mouse::Button::Left);
            same(
                &actions,
                &[],
                &format!("{name}: a click on the card is the card's"),
            );
            assert!(
                screen.app.chat.inbox.open.is_some(),
                "{name}: the inbox stays"
            );
        }
    }
}

/// #849 (4): a right click on a message of the thread side panel opens the message's menu,
/// drawn over the screen, and its items act on the thread's message.
#[test]
fn thread_panel_message_menu_is_drawn() {
    for case in [in_thread_panel(), in_post_panel()] {
        let name = case.name;
        let mut screen = Screen::new(case.app.clone());
        screen.settle();
        // The newest row of the panel: the pin notice is under it.
        let notice = screen
            .find("charlie", true)
            .unwrap_or_else(|| panic!("{name}: the panel shows its history"));
        let row = Point::new(notice.x + 40.0, notice.y - 30.0);
        screen.click(row, mouse::Button::Right);
        let copy = screen
            .find("Copy text", false)
            .unwrap_or_else(|| panic!("{name}: the menu is drawn"));
        let newest = Snowflake(FIRST + COUNT - 1);
        let menu = screen.local.account.messages.actions.menu.as_ref();
        assert!(
            menu.is_some_and(|menu| menu.channel_id == case.channel && menu.message_id == newest),
            "{name}: it is the row's menu: {menu:?}"
        );
        screen.effects.clear();
        screen.click(center(copy), mouse::Button::Left);
        let copied = screen.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Clipboard(flaxative_core::chat::ClipboardWrite::Text(text))
                    if *text == format!("filler {}", COUNT - 1)
            )
        });
        assert!(
            copied,
            "{name}: \"Copy text\" copies the row's text: {:?}",
            screen.effects
        );
    }
}
