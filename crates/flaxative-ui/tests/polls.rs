//! Polls (issue #3) on the main screen, through iced's widget protocol with the software
//! renderer: what the card of a poll and of its result show, what their buttons ask the store
//! for, the voters, the form behind the plus menu's "Create poll", the "End poll now?" confirm
//! and the lines that stand for a poll in a reply and in the DM list.

use flaxative_core::chat::EmojiRef;
use flaxative_core::chat::polls::PollBlock;
use flaxative_core::notif_settings::Clock;
use flaxative_core::settings::{PrefsChange, SettingsAction};
use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::composer::{self, CANNOT_SEND, PlusItem, plus_menu};
use flaxative_ui::screens::main::modals::{poll_create, poll_voters};
use flaxative_ui::screens::main::{self, dms, messages};
use flaxative_ui::widgets::message_content::reply_preview;
use fluxer_proto::models::PollVoters;
use fluxer_proto::prefs::DmMessagePreviewMode;
use fluxer_proto::{GatewayEvent, Permissions, PollResultsVisibility, Snowflake};
use iced::advanced::widget::Tree;
use iced::{Event, Point, Rectangle, Size, mouse};
use serde_json::{Value, json};

mod common;
use common::{
    ADA, BOB, CHARLIE, DM_ADA, GENERAL, GUILD, app_with_history, dm_message, dm_previews_app, user,
};

mod headless;
use headless::Harness;

const WINDOW: Size = Size::new(1400.0, 1000.0);
const POLL: Snowflake = Snowflake(1_554_260_200_000_000_000);
const RESULT: Snowflake = Snowflake(1_554_260_200_000_000_100);
const NOW: &str = "2026-12-10T12:00:00.000Z";
const EXPIRY: &str = "2026-12-11T12:00:00.000Z";
const LATER: &str = "2026-12-11T12:00:01.000Z";

const ALWAYS: u8 = 0;
const AFTER_END: u8 = 2;

fn author(id: u64) -> Value {
    json!({"id": id.to_string(), "username": "ada", "discriminator": "0000"})
}

/// "Lunch?" with the answers Pizza (1), Sushi (2) and Soup (3), and `votes` for each.
fn poll(visibility: u8, votes: [u32; 3]) -> Value {
    let counts: Vec<Value> = (1..)
        .zip(votes)
        .filter(|(_, count)| *count > 0)
        .map(|(id, count)| json!({"id": id, "count": count, "me_voted": false}))
        .collect();
    let mut results = json!({
        "is_finalized": false,
        "total_votes": votes.iter().sum::<u32>(),
    });
    if visibility == ALWAYS {
        results["answer_counts"] = json!(counts);
    }
    json!({
        "question": {"text": "Lunch?"},
        "answers": [
            {"answer_id": 1, "poll_media": {"text": "Pizza"}},
            {"answer_id": 2, "poll_media": {"text": "Sushi"}},
            {"answer_id": 3, "poll_media": {"text": "Soup"}},
        ],
        "expiry": EXPIRY,
        "allow_multiselect": false,
        "anonymous_voting": false,
        "moderators_see_votes": false,
        "results_visibility": visibility,
        "layout_type": 1,
        "results": results,
    })
}

fn poll_message(by: u64, poll: &Value) -> Value {
    json!({
        "id": POLL.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": author(by),
        "type": 0,
        "content": "",
        "timestamp": NOW,
        "poll": poll,
    })
}

fn result_message() -> Value {
    let field = |name: &str, value: &str| json!({"name": name, "value": value, "inline": false});
    json!({
        "id": RESULT.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": author(ADA),
        "type": 46,
        "content": "",
        "timestamp": LATER,
        "message_reference": {
            "channel_id": GENERAL.to_string(), "message_id": POLL.to_string(), "type": 0
        },
        "embeds": [{"type": "poll_result", "fields": [
            field("poll_question_text", "Lunch?"),
            field("victor_answer_votes", "2"),
            field("total_votes", "3"),
            field("victor_answer_id", "1"),
            field("victor_answer_text", "Pizza"),
        ]}],
    })
}

fn set_clock(app: &mut App, time: &str) {
    app.notif_settings
        .set_clock(Clock::Fixed(time.parse().expect("timestamp")));
}

fn app_with(messages: impl IntoIterator<Item = Value>) -> App {
    let history = messages
        .into_iter()
        .map(|message| serde_json::from_value(message).expect("message"))
        .collect();
    let mut app = app_with_history(history);
    // Signing in puts the machine's clock back.
    set_clock(&mut app, NOW);
    app
}

fn vote(answers: &[u32]) -> UserAction {
    UserAction::VotePoll {
        channel_id: GENERAL,
        message_id: POLL,
        answers: answers.to_vec(),
    }
}

/// The main screen, frame after frame: the widget tree is kept, and what the widgets publish
/// goes through `main::update` to the store.
struct Screen {
    harness: Harness,
    tree: Option<Tree>,
    local: Local,
    app: App,
}

impl Screen {
    fn new(app: App) -> Self {
        let mut screen = Self {
            harness: Harness::sized(WINDOW),
            tree: None,
            local: Local::default(),
            app,
        };
        screen.sync();
        // The list settles on its newest message.
        for _ in 0..3 {
            let redraw = Event::Window(iced::window::Event::RedrawRequested(
                std::time::Instant::now(),
            ));
            screen.frame(Point::ORIGIN, &[redraw]);
        }
        screen
    }

    fn sync(&mut self) {
        let account = &mut self.local.account;
        account.messages.sync(&self.app);
        account.threads.sync(&self.app, &account.messages);
    }

    fn apply(&mut self, event: CoreEvent) {
        self.app.apply(event);
        self.sync();
    }

    /// `message` as if a widget had published it, and what the store is asked for.
    fn send(&mut self, message: main::Message) -> Vec<UserAction> {
        let actions = main::update(&mut self.local, message, &self.app);
        for action in &actions {
            self.apply(CoreEvent::User(action.clone()));
        }
        self.sync();
        actions
    }

    fn compose(&mut self, message: composer::Message) -> Vec<UserAction> {
        self.send(main::Message::Messages(messages::Message::Composer(
            message,
        )))
    }

    /// One frame with `events` delivered at `at`: the texts it shows, and what the store was
    /// told.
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
        let actions = published
            .into_iter()
            .flat_map(|message| self.send(message))
            .collect();
        (placed, actions)
    }

    fn texts(&mut self) -> Vec<String> {
        let (placed, _) = self.frame(Point::ORIGIN, &[]);
        placed.into_iter().map(|(text, _)| text).collect()
    }

    #[track_caller]
    fn shows(&mut self, expected: &[&str]) {
        let texts = self.texts();
        for text in expected {
            assert!(texts.iter().any(|shown| shown == text), "{text}: {texts:?}");
        }
    }

    #[track_caller]
    fn hides(&mut self, unexpected: &[&str]) {
        let texts = self.texts();
        for text in unexpected {
            assert!(texts.iter().all(|shown| shown != text), "{text}: {texts:?}");
        }
    }

    /// Reveal a field inside the actual scrollable poll card, and return its visible
    /// window coordinates. Iced widget operations report unshifted text layout bounds:
    /// the separate scroll translation must be subtracted before pointer input.
    #[track_caller]
    fn poll_field_at(&mut self, label: &str) -> Point {
        for _ in 0..4 {
            let model = main::model(&self.app);
            let (point, published) = {
                let view = main::view(&model, &main::RailModel::solo(&self.app), &self.local, &self.app);
                let mut frame = match self.tree.take() {
                    Some(tree) => self.harness.frame_after(view, tree),
                    None => self.harness.frame(view),
                };
                let raw = self.harness.placed(&mut frame).into_iter().rev()
                    .find(|(text, _)| text == label)
                    .unwrap_or_else(|| panic!("{label} in poll form")).1.center();
                let mut scrolls = PollScrolls::default();
                self.harness.operate_with(&mut frame, &mut scrolls);
                let (viewport, _, translation) = scrolls.0.into_iter().rev()
                    .find(|(viewport, content, _)| {
                        content.contains(raw) && (viewport.center().x - WINDOW.width / 2.0).abs() < viewport.width / 2.0
                    })
                    .expect("the actual centered poll body scrollable");
                let at = Point::new(raw.x - translation.x, raw.y - translation.y);
                let result = if viewport.contains(at) {
                    (Some(at), Vec::new())
                } else {
                    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: viewport.center().y - at.y },
                    });
                    (None, self.harness.event(&mut frame, viewport.center(), &wheel))
                };
                self.tree = Some(frame.into_tree());
                result
            };
            for message in published {
                self.send(message);
            }
            if let Some(at) = point {
                return at;
            }
        }
        panic!("could not reveal {label} in the poll body's scroll viewport");
    }

    /// A left click on the last `label` drawn, and what the store was asked for.
    #[track_caller]
    fn click(&mut self, label: &str) -> Vec<UserAction> {
        let (placed, _) = self.frame(Point::ORIGIN, &[]);
        let bounds = placed
            .iter()
            .rev()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{label} is drawn: {placed:?}"))
            .1;
        self.click_at(bounds.center())
    }

    /// A left click on the text of the `answer`th (from 1) of the three choices. The poll's own
    /// texts are rich text, which tells an operation nothing: the choices share the room between
    /// the hint above them and the footer.
    #[track_caller]
    fn pick(&mut self, answer: u8) -> Vec<UserAction> {
        let (placed, _) = self.frame(Point::ORIGIN, &[]);
        let hint = placed
            .iter()
            .position(|(text, _)| text.starts_with("Select one"))
            .expect("the poll takes votes");
        let top = placed[hint].1.y + placed[hint].1.height;
        let row = (placed[hint + 1].1.y - top) / 3.0;
        self.click_at(Point::new(
            placed[hint].1.x + 20.0,
            top + row * (f32::from(answer) - 0.5),
        ))
    }

    fn click_at(&mut self, at: Point) -> Vec<UserAction> {
        let events = [
            Event::Mouse(mouse::Event::CursorMoved { position: at }),
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        ];
        // Resting on an author asks for their profile ahead: not what a click does.
        self.frame(at, &events)
            .1
            .into_iter()
            .filter(|action| !matches!(action, UserAction::HoverProfile { .. }))
            .collect()
    }

    fn modals(&self) -> Vec<main::Modal> {
        main::open_modals(&self.local, &self.app)
    }
}

/// The actual scroll viewport, unshifted content bounds and current translation.
#[derive(Default)]
struct PollScrolls(Vec<(Rectangle, Rectangle, iced::Vector)>);

impl iced::advanced::widget::Operation for PollScrolls {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        _id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.0.push((bounds, content, translation));
    }
}

/// `actions` are `expected` (the store's actions are compared as they print).
#[track_caller]
fn same(actions: &[UserAction], expected: &[UserAction]) {
    assert_eq!(format!("{actions:?}"), format!("{expected:?}"));
}

#[test]
fn a_vote_is_picked_cast_and_removed() {
    let mut screen = Screen::new(app_with([poll_message(ADA, &poll(ALWAYS, [2, 0, 0]))]));
    screen.shows(&[
        "Public poll. Everyone in this channel can see how you vote.",
        "Select one answer",
        "2 votes",
        "1 day left",
    ]);
    screen.hides(&["100%", "Remove vote"]);

    same(&screen.click("Vote"), &[]);
    same(&screen.pick(1), &[]);
    // One answer only: the second choice takes the first one's place.
    same(&screen.pick(2), &[]);
    same(&screen.click("Vote"), &[vote(&[2])]);

    screen.shows(&["67%", "33%", "0%", "3 votes", "Remove vote"]);
    screen.hides(&["Vote", "Show results"]);
    same(&screen.click("Remove vote"), &[vote(&[])]);
    screen.shows(&["Vote", "2 votes"]);
    // Nothing is left of the first choice.
    same(&screen.click("Vote"), &[]);
}

#[test]
fn more_answers_are_picked_and_taken_back() {
    let mut multiple = poll(ALWAYS, [0; 3]);
    multiple["allow_multiselect"] = json!(true);
    let mut screen = Screen::new(app_with([poll_message(ADA, &multiple)]));
    screen.shows(&["Select one or more answers"]);
    for answer in [1, 3, 2, 1] {
        same(&screen.pick(answer), &[]);
    }
    same(&screen.click("Vote"), &[vote(&[3, 2])]);
}

#[test]
fn results_are_looked_at_before_voting() {
    let mut screen = Screen::new(app_with([poll_message(ADA, &poll(ALWAYS, [3, 1, 0]))]));
    same(&screen.click("Show results"), &[]);
    screen.shows(&[
        "75%", "25%", "0%", "3 votes", "1 vote", "4 votes", "Go back",
    ]);
    screen.hides(&["Vote"]);
    same(&screen.click("Go back"), &[]);
    screen.hides(&["75%"]);
    screen.shows(&["Vote", "Show results"]);
}

#[test]
fn hidden_counts_are_not_offered() {
    let mut screen = Screen::new(app_with([poll_message(ADA, &poll(AFTER_END, [3, 1, 0]))]));
    screen.shows(&["Results show when the poll ends.", "4 votes", "Vote"]);
    screen.hides(&["Show results", "75%"]);
    // The votes behind the total are hidden too.
    same(&screen.click("4 votes"), &[]);
    same(&screen.pick(3), &[]);
    same(&screen.click("Vote"), &[vote(&[3])]);
    screen.shows(&["Results show when the poll ends.", "Remove vote"]);
    screen.hides(&["75%"]);
}

#[test]
fn a_closed_poll_shows_its_results_and_takes_no_vote() {
    let mut app = app_with([poll_message(ADA, &poll(ALWAYS, [3, 1, 0]))]);
    set_clock(&mut app, LATER);
    let mut screen = Screen::new(app);
    screen.shows(&["75%", "25%", "Poll closed"]);
    screen.hides(&["Vote", "Show results", "Remove vote", "Select one answer"]);
}

#[test]
fn voters_open_from_an_answers_votes() {
    let mut screen = Screen::new(app_with([poll_message(ADA, &poll(ALWAYS, [3, 1, 0]))]));
    let open = |answer| UserAction::OpenPollVoters {
        channel_id: GENERAL,
        message_id: POLL,
        answer,
    };
    screen.click("Show results");
    same(&screen.click("1 vote"), &[open(2)]);
    assert_eq!(screen.modals(), [main::Modal::PollVoters]);
    screen.shows(&["Pizza, 3 votes", "Sushi, 1 vote", poll_voters::LOADING]);

    let page: PollVoters = serde_json::from_value(json!({"users": [
        {"id": BOB.to_string(), "username": "voter", "discriminator": "0000"},
    ]}))
    .expect("page");
    screen.apply(CoreEvent::Api(ApiResult::PollVoters {
        channel_id: GENERAL,
        message_id: POLL,
        answer: 2,
        after: None,
        limit: 25,
        page,
    }));
    screen.hides(&[poll_voters::LOADING, poll_voters::EMPTY]);
    let voters = poll_voters::model(&screen.app).expect("open");
    assert_eq!(voters.rows.len(), 1);

    same(&screen.click("Pizza, 3 votes"), &[open(1)]);
    screen.shows(&[poll_voters::LOADING]);
    let close = messages::Message::PollVoters(poll_voters::Message::Close);
    same(
        &screen.send(main::Message::Messages(close)),
        &[UserAction::ClosePollVoters],
    );
    assert_eq!(screen.modals(), []);
}

#[test]
fn a_result_leads_to_its_poll() {
    let mut app = app_with([
        poll_message(ADA, &poll(ALWAYS, [2, 1, 0])),
        result_message(),
    ]);
    set_clock(&mut app, LATER);
    let mut screen = Screen::new(app);
    screen.shows(&["Winning answer · 67%"]);
    same(
        &screen.click("View poll"),
        &[UserAction::JumpToMessage {
            channel_id: GENERAL,
            message_id: POLL,
        }],
    );
}

#[test]
fn ending_a_poll_asks_first() {
    let mut screen = Screen::new(app_with([poll_message(CHARLIE, &poll(ALWAYS, [0; 3]))]));
    let end = |confirmed| UserAction::EndPoll {
        channel_id: GENERAL,
        message_id: POLL,
        confirmed,
    };
    screen.apply(CoreEvent::User(end(false)));
    screen.shows(&[
        "End poll now?",
        "Voting stops right away and everyone sees the final results.",
    ]);
    same(&screen.click("End poll"), &[end(true)]);
    screen.hides(&["End poll now?"]);
}

#[test]
fn the_plus_menu_offers_a_poll_where_it_can_be_posted() {
    assert_eq!(PlusItem::CreatePoll.label(), "Create poll");
    for (block, can_send, offered) in [
        (None, true, true),
        (Some(PollBlock::Slowmode), true, true),
        (Some(PollBlock::Permission), true, false),
        (Some(PollBlock::Permission), false, true),
        (Some(PollBlock::Channel), true, false),
        (Some(PollBlock::Channel), false, false),
    ] {
        assert_eq!(
            plus_menu::offers_poll(block, can_send),
            offered,
            "{block:?}, can send: {can_send}"
        );
    }
    assert!(!plus_menu::disabled(PlusItem::CreatePoll, true, false));
    assert_eq!(plus_menu::hint(PlusItem::CreatePoll, true, false), None);
    assert!(plus_menu::disabled(PlusItem::CreatePoll, false, true));
    assert_eq!(
        plus_menu::hint(PlusItem::CreatePoll, false, true),
        Some(CANNOT_SEND)
    );
}

#[test]
fn a_poll_is_filled_in_and_posted() {
    use poll_create::Message as Form;

    let mut screen = Screen::new(app_with([]));
    screen.compose(composer::Message::PlusItem(PlusItem::CreatePoll));
    assert_eq!(screen.modals(), [main::Modal::PollCreate]);
    screen.shows(&[
        poll_create::TITLE,
        poll_create::QUESTION,
        poll_create::ADD_ANSWER,
        "Results always shown",
    ]);

    let fill = |screen: &mut Screen, message| {
        let actions = screen.compose(composer::Message::PollModal(message));
        assert!(actions.is_empty(), "{actions:?}");
    };
    // What is missing is said, and the form stays.
    same(&screen.click(poll_create::POST), &[]);
    screen.shows(&["Enter a question."]);
    fill(&mut screen, Form::Question("Lunch?".to_owned()));
    let app = screen.app.clone();
    screen.local.account.messages.composer.pick_poll_emoji(
        GENERAL,
        None,
        &EmojiRef::Unicode("🍽️".to_owned()),
        &app,
    );
    screen.hides(&["Enter a question."]);
    screen.shows(&["8 / 300"]);
    same(&screen.click(poll_create::POST), &[]);
    screen.shows(&["Add at least one answer."]);

    fill(&mut screen, Form::Answer(0, "Pizza".to_owned()));
    screen.shows(&["5 / 55"]);
    fill(
        &mut screen,
        Form::AnswerEmoji(0, Some(EmojiRef::Unicode("🍕".to_owned()))),
    );
    fill(&mut screen, Form::Answer(1, "x".repeat(80)));
    fill(&mut screen, Form::AddAnswer);
    fill(&mut screen, Form::Answer(2, "Soup".to_owned()));
    fill(&mut screen, Form::RemoveAnswer(1));
    fill(&mut screen, Form::Duration(72));
    fill(&mut screen, Form::Anonymous(true));
    // An anonymous poll hides its counts until it ends, unless told otherwise.
    screen.shows(&["Results shown when the poll ends"]);
    // More Options can be below the clipped body; scroll the actual viewport and click
    // the translated visible label rather than an off-card layout coordinate.
    let more = screen.poll_field_at(poll_create::MORE_OPTIONS);
    same(&screen.click_at(more), &[]);
    screen.shows(&[poll_create::MULTIPLE]);
    let _ = screen.poll_field_at(poll_create::MULTIPLE);
    fill(&mut screen, Form::Multiple(true));

    let posted = screen.click(poll_create::POST);
    let [UserAction::SendPoll { channel_id, poll }] = posted.as_slice() else {
        panic!("{posted:?}");
    };
    assert_eq!(*channel_id, GENERAL);
    assert_eq!(poll.question.text, "Lunch?🍽️");
    let answers: Vec<&str> = poll
        .answers
        .iter()
        .map(|answer| answer.poll_media.text.as_str())
        .collect();
    assert_eq!(answers, ["Pizza", "Soup"]);
    assert_eq!(poll.answers[0].poll_media.emoji.as_ref().map(|emoji| emoji.name.as_str()), Some("🍕"));
    assert_eq!(poll.duration, 72);
    assert!(poll.allow_multiselect && poll.anonymous_voting);
    assert_eq!(poll.results_visibility, PollResultsVisibility::AfterEnd);
    assert_eq!(screen.modals(), []);
}

#[test]
fn the_form_keeps_to_the_limits() {
    let app = app_with([]);
    let mut form = Some(poll_create::Form::default());
    let mut update = |message| {
        assert!(poll_create::update(&mut form, message, &app, GENERAL).is_empty());
        poll_create::model(&app, GENERAL, form.as_ref().expect("open"))
    };
    update(poll_create::Message::Question("é".repeat(400)));
    let model = update(poll_create::Message::Answer(1, "é".repeat(80)));
    assert_eq!(model.question.chars().count(), 300);
    assert_eq!(model.answers[1].chars().count(), 55);

    let mut model = model;
    for _ in 0..20 {
        model = update(poll_create::Message::AddAnswer);
    }
    assert_eq!(model.answers.len(), 10);
    assert!(!model.can_add);
    for _ in 0..20 {
        model = update(poll_create::Message::RemoveAnswer(0));
    }
    assert_eq!(model.answers.len(), 1);
    assert!(!model.can_remove);
}

#[test]
fn a_poll_without_permission_is_not_posted() {
    let mut app = app_with([]);
    // Charlie owns the fixture's guild.
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("the guild");
    guild.guild.owner_id = Snowflake(ADA);
    let everyone = guild.roles.get_mut(&GUILD).expect("@everyone");
    everyone.permissions = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    let mut form = Some(poll_create::Form::default());
    for message in [
        poll_create::Message::Question("Lunch?".to_owned()),
        poll_create::Message::Answer(0, "Pizza".to_owned()),
        poll_create::Message::Post,
    ] {
        same(&poll_create::update(&mut form, message, &app, GENERAL), &[]);
    }
    let form = form.expect("nothing typed is lost");
    let model = poll_create::model(&app, GENERAL, &form);
    assert_eq!(model.question, "Lunch?");
    assert!(!model.can_post);
}

#[test]
fn a_poll_between_two_cannot_be_anonymous() {
    let mut app = dm_previews_app();
    let form = poll_create::Form::default();
    assert_eq!(poll_create::model(&app, DM_ADA, &form).anonymous, None);
    assert_eq!(
        poll_create::model(&app, GENERAL, &form).anonymous,
        Some(false)
    );
    app.channels
        .by_id
        .get_mut(&DM_ADA)
        .expect("dm")
        .r#type = fluxer_proto::ChannelType::GroupDm;
    assert_eq!(poll_create::model(&app, DM_ADA, &form).anonymous, None);
}

#[test]
fn anonymous_poll_creation_discloses_the_channel_moderator_setting() {
    let mut app = app_with([]);
    app.channels
        .by_id
        .get_mut(&GENERAL)
        .expect("channel")
        .moderators_see_anonymous_votes = true;
    let mut form = Some(poll_create::Form::default());
    poll_create::update(
        &mut form,
        poll_create::Message::Anonymous(true),
        &app,
        GENERAL,
    );
    let model = poll_create::model(&app, GENERAL, form.as_ref().expect("open"));
    assert_eq!(model.privacy.map(|(privacy, _)| privacy), Some(flaxative_core::chat::PollPrivacy::Moderators));
    assert_eq!(model.visibility, PollResultsVisibility::AfterEnd);
    assert!(model.privacy.is_some_and(|(_, disclosure)| {
        disclosure == "Anonymous poll. Moderators will see how you voted when the poll ends, other members won't."
    }));
}

#[test]
fn replies_and_the_dm_list_say_what_a_poll_asks() {
    let target = poll_message(ADA, &poll(ALWAYS, [0; 3]));
    let mut reply = json!({
        "id": RESULT.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": author(BOB),
        "type": 19,
        "content": "Soup!",
        "timestamp": LATER,
        "message_reference": {
            "channel_id": GENERAL.to_string(), "message_id": POLL.to_string(), "type": 0
        },
    });
    reply["referenced_message"] = target.clone();
    let app = app_with([target, reply]);
    let reply = &app.messages.by_channel[&GENERAL].items[&RESULT].message;
    let line = reply_preview::model(&app, reply, Some(GUILD)).expect("a reply");
    assert_eq!(line.text(), "Poll: Lunch?");

    let mut app = dm_previews_app();
    let mut last = dm_message(DM_ADA, POLL.0, ADA, "");
    last["poll"] = poll(ALWAYS, [0; 3]);
    let last = GatewayEvent::from_dispatch("MESSAGE_CREATE", last).expect("message");
    app.apply(CoreEvent::Gateway(last));
    // Not only the unread ones.
    let all = PrefsChange::DmMessagePreviewMode(DmMessagePreviewMode::All);
    user(
        &mut app,
        UserAction::Settings(SettingsAction::WritePrefs(vec![all])),
    );
    let row = dms::rows(&app)
        .into_iter()
        .find(|row| row.channel_id == DM_ADA)
        .expect("ada's DM");
    let preview = dms::preview(&app, &row).expect("a preview");
    assert_eq!(preview.text, "Poll: Lunch?");
}
