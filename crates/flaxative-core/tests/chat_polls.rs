//! Polls (issue #3): voting (optimistic, one request at a time, failures and retries), the
//! server's vote events in any order and twice, hidden counts, ending, voters, results, and
//! posting one from the composer.

use std::time::Duration;

use flaxative_core::chat::polls::{duration_label, moderators_see_votes, prepare_poll};
use flaxative_core::chat::{
    ChatLimits, Confirm, MessageAction, PollBlock, PollError, PollModel, PollPrivacy,
    PollResultModel, poll_block, poll_model, poll_summary,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, TimerId,
    UserAction,
};
use fluxer_proto::models::{PollCreate, PollCreateAnswer, PollMedia, PollQuestion, PollVoters};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, Permissions, PollResultsVisibility, ReadyPayload,
    Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const THREAD: Snowflake = Snowflake(1_554_245_923_565_993_985);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const POLL: Snowflake = Snowflake(1_554_250_000_000_000_002);
const RESULT: Snowflake = Snowflake(1_554_250_000_000_000_009);

const NOW: &str = "2026-12-10T12:00:00.000Z";
const EXPIRY: &str = "2026-12-11T12:00:00.000Z";
const LATER: &str = "2026-12-11T12:00:01.000Z";

const ALWAYS: u8 = 0;
const AFTER_VOTING: u8 = 1;
const AFTER_END: u8 = 2;

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn api(result: ApiResult) -> CoreEvent {
    CoreEvent::Api(result)
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("dispatch"))
}

fn poll(author: Snowflake, visibility: u8, results: &Value) -> Value {
    json!({
        "id": POLL.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": author.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": NOW,
        "poll": {
            "question": {"text": "-# Lunch?"},
            "answers": [
                {"answer_id": 1, "poll_media": {"text": "Pizza", "emoji": {"id": null, "name": "🍕"}}},
                {"answer_id": 2, "poll_media": {"text": "Sushi"}},
                {"answer_id": 5, "poll_media": {"text": "Soup"}},
            ],
            "expiry": EXPIRY,
            "allow_multiselect": false,
            "anonymous_voting": false,
            "moderators_see_votes": false,
            "results_visibility": visibility,
            "layout_type": 1,
            "results": results,
        },
    })
}

fn counts(entries: &[(u32, u32, bool)]) -> Value {
    let total: u32 = entries.iter().map(|(_, count, _)| count).sum();
    let entries: Vec<Value> = entries
        .iter()
        .map(|(id, count, me)| json!({"id": id, "count": count, "me_voted": me}))
        .collect();
    json!({"is_finalized": false, "total_votes": total, "answer_counts": entries})
}

fn message(value: Value) -> Message {
    serde_json::from_value(value).expect("message")
}

fn at(app: &mut App, time: &str) {
    app.notif_settings
        .set_clock(Clock::Fixed(time.parse().expect("timestamp")));
}

fn app_with(value: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(api(ApiResult::Discover(well_known)));
    app.apply(api(ApiResult::Login(login)));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    // Signing in puts the machine's clock back.
    at(&mut app, NOW);
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: vec![message(value)],
    }));
    app
}

fn model(app: &App) -> PollModel {
    let record = &app.messages.by_channel[&TEXT].items[&POLL];
    poll_model(app, &record.message).expect("a poll")
}

/// `(answer, count, mine)` of the answers with a vote, then the total.
fn shown(app: &App) -> (Vec<(u32, u32, bool)>, u32) {
    let model = model(app);
    let rows = model
        .answers
        .iter()
        .filter(|answer| answer.count > 0 || answer.mine)
        .map(|answer| (answer.id, answer.count, answer.mine))
        .collect();
    (rows, model.total)
}

fn vote(answers: &[u32]) -> CoreEvent {
    user(UserAction::VotePoll {
        channel_id: TEXT,
        message_id: POLL,
        answers: answers.to_vec(),
    })
}

fn voted(answers: &[u32]) -> CoreEvent {
    api(ApiResult::PollVoted {
        channel_id: TEXT,
        message_id: POLL,
        answers: answers.to_vec(),
    })
}

fn end(confirmed: bool) -> CoreEvent {
    user(UserAction::EndPoll {
        channel_id: TEXT,
        message_id: POLL,
        confirmed,
    })
}

fn vote_event(name: &str, who: Option<Snowflake>, answer: Option<u32>) -> CoreEvent {
    let mut d = json!({"channel_id": TEXT.to_string(), "message_id": POLL.to_string()});
    if let Some(who) = who {
        d["user_id"] = json!(who.to_string());
    }
    if let Some(answer) = answer {
        d["answer_id"] = json!(answer);
    }
    dispatch(name, d)
}

fn added(who: Option<Snowflake>, answer: Option<u32>) -> CoreEvent {
    vote_event("MESSAGE_POLL_VOTE_ADD", who, answer)
}

fn removed(who: Option<Snowflake>, answer: Option<u32>) -> CoreEvent {
    vote_event("MESSAGE_POLL_VOTE_REMOVE", who, answer)
}

fn own_votes(answers: &[u32]) -> CoreEvent {
    dispatch(
        "MESSAGE_POLL_OWN_VOTES_UPDATE",
        json!({
            "channel_id": TEXT.to_string(),
            "message_id": POLL.to_string(),
            "answer_ids": answers,
        }),
    )
}

fn result_message(author: Snowflake) -> Value {
    let field = |name: &str, value: &str| json!({"name": name, "value": value, "inline": false});
    json!({
        "id": RESULT.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": author.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 46,
        "content": "",
        "timestamp": LATER,
        "message_reference": {
            "channel_id": TEXT.to_string(), "message_id": POLL.to_string(), "type": 0
        },
        "embeds": [{"type": "poll_result", "fields": [
            field("poll_question_text", "-# Lunch?"),
            field("victor_answer_votes", "2"),
            field("total_votes", "3"),
            field("victor_answer_id", "1"),
            field("victor_answer_text", "Pizza"),
        ]}],
    })
}

/// The poll requests among `effects`.
fn requests(effects: &[Effect]) -> Vec<(EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => matches!(
                req,
                ApiRequest::VotePoll { .. }
                    | ApiRequest::EndPoll { .. }
                    | ApiRequest::FetchMessage { .. }
                    | ApiRequest::FetchPollVoters { .. }
            )
            .then(|| (*id, req.clone())),
            _ => None,
        })
        .collect()
}

fn one(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let mut found = requests(effects);
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

/// The id of the one vote request, which asks for `answers`.
fn sent_vote(effects: &[Effect], answers: &[u32]) -> EffectId {
    let (id, request) = one(effects);
    let ApiRequest::VotePoll {
        channel_id,
        message_id,
        answers: sent,
    } = request
    else {
        panic!("{request:?}");
    };
    assert_eq!((channel_id, message_id), (TEXT, POLL));
    assert_eq!(sent, answers);
    id
}

fn is_fetch(effects: &[Effect]) -> bool {
    matches!(
        one(effects).1,
        ApiRequest::FetchMessage {
            channel_id: TEXT,
            message_id: POLL
        }
    )
}

fn schedules(effects: &[Effect], wanted: Duration) -> Vec<TimerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == wanted => Some(*id),
            _ => None,
        })
        .collect()
}

fn failed(id: EffectId, code: &str) -> CoreEvent {
    CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some(code.to_owned()),
            message: String::new(),
        },
    }
}

fn toast(app: &App) -> Option<&str> {
    app.chat.thread_admin.toast.as_deref()
}

#[test]
fn a_vote_shows_at_once_and_its_echoes_change_nothing() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[(1, 2, false)])));
    assert!(!model(&app).voted);
    let effects = app.apply(vote(&[1]));
    sent_vote(&effects, &[1]);
    let after = (vec![(1, 3, true)], 3);
    assert_eq!(shown(&app), after);

    // The echo before the answer, the answer, and the echo again.
    for event in [
        added(Some(ME), Some(1)),
        voted(&[1]),
        added(Some(ME), Some(1)),
        own_votes(&[1]),
    ] {
        assert!(requests(&app.apply(event)).is_empty());
        assert_eq!(shown(&app), after);
    }

    // Moving the vote: the server says REMOVE then ADD.
    app.apply(vote(&[2]));
    let after = (vec![(1, 2, false), (2, 1, true)], 3);
    assert_eq!(shown(&app), after);
    for event in [
        removed(Some(ME), Some(1)),
        added(Some(ME), Some(2)),
        voted(&[2]),
    ] {
        app.apply(event);
        assert_eq!(shown(&app), after);
    }

    // Retracting sends no answers.
    let effects = app.apply(vote(&[]));
    sent_vote(&effects, &[]);
    assert_eq!(shown(&app), (vec![(1, 2, false)], 2));
    app.apply(voted(&[]));
    app.apply(removed(Some(ME), Some(2)));
    assert_eq!(shown(&app), (vec![(1, 2, false)], 2));
}

#[test]
fn a_newer_wish_waits_for_the_request_on_its_way() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    sent_vote(&app.apply(vote(&[1])), &[1]);
    assert!(requests(&app.apply(vote(&[2]))).is_empty());
    assert!(requests(&app.apply(vote(&[5]))).is_empty());
    assert_eq!(shown(&app), (vec![(5, 1, true)], 1));
    // Only the last one goes out.
    sent_vote(&app.apply(voted(&[1])), &[5]);
    assert_eq!(shown(&app), (vec![(5, 1, true)], 1));
    assert!(requests(&app.apply(voted(&[5]))).is_empty());
    assert_eq!(shown(&app), (vec![(5, 1, true)], 1));

    // A wish that comes back to what is being sent needs no second request.
    sent_vote(&app.apply(vote(&[1])), &[1]);
    app.apply(vote(&[2]));
    app.apply(vote(&[1]));
    assert!(requests(&app.apply(voted(&[1]))).is_empty());
    assert_eq!(shown(&app), (vec![(1, 1, true)], 1));
}

#[test]
fn a_refused_vote_goes_back() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[(1, 2, true)])));
    let id = sent_vote(&app.apply(vote(&[2])), &[2]);
    assert!(requests(&app.apply(failed(id, "COMMUNICATION_DISABLED"))).is_empty());
    assert_eq!(shown(&app), (vec![(1, 2, true)], 2));
    assert_eq!(
        toast(&app),
        Some("You can't vote in polls while you're timed out.")
    );

    // The user changed their mind meanwhile: that one is tried.
    let id = sent_vote(&app.apply(vote(&[2])), &[2]);
    app.apply(vote(&[5]));
    let effects = app.apply(failed(id, "UNKNOWN_POLL_ANSWER"));
    sent_vote(&effects, &[5]);
    app.apply(voted(&[5]));

    // An ended poll is asked for again, and a newer wish is no use.
    let id = sent_vote(&app.apply(vote(&[2])), &[2]);
    app.apply(vote(&[1]));
    assert!(is_fetch(&app.apply(failed(id, "POLL_EXPIRED"))));
    assert_eq!(toast(&app), Some("This poll has ended."));
    assert_eq!(shown(&app), (vec![(1, 1, false), (5, 1, true)], 2));
}

#[test]
fn a_rate_limited_vote_is_sent_again() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    let id = sent_vote(&app.apply(vote(&[1])), &[1]);
    let after = Duration::from_millis(1_700);
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited { retry_after: after },
    });
    assert!(requests(&effects).is_empty());
    assert_eq!(shown(&app), (vec![(1, 1, true)], 1));
    let timers = schedules(&effects, after);
    assert_eq!(timers.len(), 1, "{effects:?}");
    // The newest wish goes, once.
    assert!(requests(&app.apply(vote(&[2]))).is_empty());
    sent_vote(&app.apply(CoreEvent::Timer(timers[0])), &[2]);
    assert!(toast(&app).is_none());
}

#[test]
fn votes_the_poll_does_not_take_are_not_sent() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    for answers in [&[3][..], &[1, 2]] {
        assert!(requests(&app.apply(vote(answers))).is_empty());
        assert_eq!(shown(&app), (vec![], 0));
    }
    // Not a message of this channel.
    let elsewhere = user(UserAction::VotePoll {
        channel_id: DM,
        message_id: POLL,
        answers: vec![1],
    });
    assert!(requests(&app.apply(elsewhere)).is_empty());
    at(&mut app, LATER);
    assert!(requests(&app.apply(vote(&[1]))).is_empty());
    assert!(!model(&app).can_vote);

    let mut multiple = poll(ADA, ALWAYS, &counts(&[]));
    multiple["poll"]["allow_multiselect"] = json!(true);
    let mut app = app_with(multiple);
    sent_vote(&app.apply(vote(&[5, 1, 5])), &[1, 5]);
    assert_eq!(shown(&app), (vec![(1, 1, true), (5, 1, true)], 2));
}

#[test]
fn other_users_votes_count_once() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[(1, 1, false)])));
    app.apply(added(Some(BOB), Some(2)));
    app.apply(added(Some(BOB), Some(2)));
    assert_eq!(shown(&app), (vec![(1, 1, false), (2, 1, false)], 2));
    app.apply(removed(Some(BOB), Some(2)));
    app.apply(removed(Some(BOB), Some(2)));
    assert_eq!(shown(&app), (vec![(1, 1, false)], 1));
    app.apply(added(Some(BOB), Some(2)));
    assert_eq!(shown(&app), (vec![(1, 1, false), (2, 1, false)], 2));

    // Held votes, the user's own among them.
    let many = |votes: Value| json!({"channel_id": TEXT.to_string(), "message_id": POLL.to_string(), "votes": votes});
    app.apply(dispatch(
        "MESSAGE_POLL_VOTE_ADD_MANY",
        many(json!([
            {"user_id": ADA.to_string(), "answer_id": 5},
            {"user_id": ME.to_string(), "answer_id": 5},
            {"user_id": BOB.to_string(), "answer_id": 2},
        ])),
    ));
    assert_eq!(
        shown(&app),
        (vec![(1, 1, false), (2, 1, false), (5, 2, true)], 4)
    );
    app.apply(dispatch(
        "MESSAGE_POLL_VOTE_REMOVE_MANY",
        many(json!([{"user_id": ME.to_string(), "answer_id": 5}])),
    ));
    assert_eq!(
        shown(&app),
        (vec![(1, 1, false), (2, 1, false), (5, 1, false)], 3)
    );

    // An event of a message that is not loaded, or of an answer nobody has heard of.
    app.apply(dispatch(
        "MESSAGE_POLL_VOTE_ADD",
        json!({"channel_id": DM.to_string(), "message_id": "7", "answer_id": 1}),
    ));
    app.apply(removed(Some(ADA), Some(99)));
    assert_eq!(model(&app).answers.len(), 3);
}

#[test]
fn an_anonymous_vote_is_counted_by_its_events() {
    let mut value = poll(ADA, ALWAYS, &counts(&[(1, 1, false)]));
    value["poll"]["anonymous_voting"] = json!(true);
    let mut app = app_with(value);
    app.apply(vote(&[1]));
    // The choice shows; the count waits, since the event does not say whose vote it is.
    assert_eq!(shown(&app), (vec![(1, 1, true)], 1));
    app.apply(added(None, Some(1)));
    app.apply(voted(&[1]));
    app.apply(own_votes(&[1]));
    assert_eq!(shown(&app), (vec![(1, 2, true)], 2));
    // Two events alike are two voters.
    app.apply(added(None, Some(2)));
    app.apply(added(None, Some(2)));
    assert_eq!(shown(&app), (vec![(1, 2, true), (2, 2, false)], 4));

    let model = model(&app);
    assert!(!model.can_see_voters);
    let (privacy, text) = model.privacy.expect("sent");
    assert_eq!(privacy, PollPrivacy::Anonymous);
    assert_eq!(text, "Anonymous poll. Nobody else can see how you vote.");
}

#[test]
fn hidden_counts_show_after_voting() {
    let hidden = json!({"is_finalized": false, "total_votes": 2, "me_answer_ids": []});
    let mut app = app_with(poll(ADA, AFTER_VOTING, &hidden));
    let before = model(&app);
    assert!(!before.counts_visible && !before.can_preview && !before.shows_results(true));
    assert_eq!(before.waiting, Some("Results show after you vote."));
    app.apply(added(None, None));
    assert_eq!(shown(&app), (vec![], 3));

    app.apply(vote(&[1]));
    assert!(is_fetch(&app.apply(voted(&[1]))));
    let still = model(&app);
    assert!(still.voted && !still.counts_visible);
    app.apply(api(ApiResult::Edited(Box::new(message(poll(
        ADA,
        AFTER_VOTING,
        &counts(&[(1, 2, true), (2, 2, false)]),
    ))))));
    assert_eq!(shown(&app), (vec![(1, 2, true), (2, 2, false)], 4));
    assert!(model(&app).shows_results(false));

    // From here each vote says only that there was one: the counts are asked for, not at once.
    let effects = app.apply(added(None, None));
    assert!(requests(&effects).is_empty());
    let timers = schedules(&effects, Duration::from_secs(10));
    assert_eq!(timers.len(), 1);
    assert!(schedules(&app.apply(added(None, None)), Duration::from_secs(10)).is_empty());
    assert_eq!(model(&app).total, 6);
    assert!(is_fetch(&app.apply(CoreEvent::Timer(timers[0]))));
}

#[test]
fn counts_hidden_until_the_end() {
    let hidden = json!({"is_finalized": false, "total_votes": 3, "me_answer_ids": [1]});
    let mut app = app_with(poll(ADA, AFTER_END, &hidden));
    let open = model(&app);
    assert!(open.voted && !open.counts_visible);
    assert_eq!(open.waiting, Some("Results show when the poll ends."));

    // The result message says that the final counts are ready.
    at(&mut app, LATER);
    assert!(!model(&app).counts_visible);
    let effects = app.apply(dispatch("MESSAGE_CREATE", result_message(ADA)));
    assert!(is_fetch(&effects));
    let mut last = counts(&[(1, 2, true), (5, 1, false)]);
    last["is_finalized"] = json!(true);
    app.apply(api(ApiResult::Edited(Box::new(message(poll(
        ADA, AFTER_END, &last,
    ))))));
    let closed = model(&app);
    assert!(closed.closed && closed.counts_visible && !closed.tied());
    let rows: Vec<_> = closed
        .answers
        .iter()
        .map(|answer| (answer.percent, answer.winner))
        .collect();
    assert_eq!(rows, [(67, true), (0, false), (33, false)]);
    assert_eq!(closed.status, "Poll closed");

    // An unknown visibility shows nothing it should not.
    let app = app_with(poll(ADA, 9, &hidden));
    assert!(!model(&app).counts_visible);
}

#[test]
fn a_result_message_refreshes_visible_but_not_final_counts() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[(1, 2, false)])));
    at(&mut app, "2026-12-12T12:00:00.000Z");
    let effects = app.apply(dispatch("MESSAGE_CREATE", result_message(ADA)));
    assert!(is_fetch(&effects), "final counts can settle after expiry");
}

#[test]
fn refresh_timer_does_not_reopen_a_deleted_poll() {
    let hidden = json!({"is_finalized": false, "total_votes": 3, "me_answer_ids": [1]});
    let mut app = app_with(poll(ADA, AFTER_VOTING, &hidden));
    let effects = app.apply(added(None, None));
    let timers = schedules(&effects, Duration::from_secs(10));
    let [timer] = timers.as_slice() else {
        panic!("{effects:?}");
    };
    app.apply(dispatch(
        "MESSAGE_DELETE",
        json!({"id": POLL.to_string(), "channel_id": TEXT.to_string()}),
    ));
    assert!(requests(&app.apply(CoreEvent::Timer(*timer))).is_empty());
}

#[test]
fn a_thread_poll_uses_parent_poll_and_thread_send_permissions() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    app.channels.by_id.insert(
        THREAD,
        serde_json::from_value(json!({
            "id": THREAD.to_string(),
            "type": 11,
            "guild_id": GUILD.to_string(),
            "parent_id": TEXT.to_string(),
        }))
        .expect("thread channel"),
    );
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.guild.owner_id = ADA;
    let everyone = guild.roles.get_mut(&GUILD).expect("@everyone");
    everyone.permissions = Permissions::VIEW_CHANNEL
        | Permissions::SEND_MESSAGES
        | Permissions::SEND_POLLS
        | Permissions::SEND_MESSAGES_IN_THREADS;
    assert_eq!(poll_block(&app, THREAD), None);
    assert_eq!(send(&mut app, THREAD).len(), 1);

    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.roles.get_mut(&GUILD).expect("@everyone").permissions &=
        !Permissions::SEND_MESSAGES_IN_THREADS;
    assert_eq!(poll_block(&app, THREAD), Some(PollBlock::Permission));
}

#[test]
fn thread_poll_privacy_uses_the_parent_channel_snapshot() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    app.channels
        .by_id
        .get_mut(&TEXT)
        .expect("parent channel")
        .moderators_see_anonymous_votes = true;
    app.channels.by_id.insert(
        THREAD,
        serde_json::from_value(json!({
            "id": THREAD.to_string(),
            "type": 11,
            "guild_id": GUILD.to_string(),
            "parent_id": TEXT.to_string(),
        }))
        .expect("thread channel"),
    );
    assert!(moderators_see_votes(&app, THREAD));
}

#[test]
fn an_update_keeps_what_it_does_not_say() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[(1, 2, true)])));
    let update = |results: Value, expiry: &str| {
        let mut value = poll(ADA, ALWAYS, &results);
        value["poll"]["expiry"] = json!(expiry);
        dispatch("MESSAGE_UPDATE", value)
    };
    // The same for everyone, so without the user's votes.
    app.apply(update(
        json!({"is_finalized": false, "total_votes": 4, "answer_counts": [{"id": 1, "count": 4}]}),
        EXPIRY,
    ));
    assert_eq!(shown(&app), (vec![(1, 4, true)], 4));

    // Ended early; an older update does not open it again.
    app.apply(update(
        json!({"is_finalized": true, "total_votes": 4, "answer_counts": [{"id": 1, "count": 4}]}),
        NOW,
    ));
    assert!(model(&app).closed);
    app.apply(update(
        json!({"is_finalized": false, "total_votes": 4, "answer_counts": [{"id": 1, "count": 4}]}),
        EXPIRY,
    ));
    assert!(model(&app).closed);

    // An update without a poll leaves it.
    app.apply(dispatch(
        "MESSAGE_UPDATE",
        json!({"id": POLL.to_string(), "channel_id": TEXT.to_string(), "pinned": true}),
    ));
    assert_eq!(shown(&app), (vec![(1, 4, true)], 4));
}

#[test]
fn only_the_author_ends_a_poll_after_a_confirm() {
    let offers = |app: &App| {
        flaxative_core::chat::message_actions(app, TEXT, POLL, false)
            .menu
            .iter()
            .flat_map(|group| &group.items)
            .any(|item| item.action == MessageAction::EndPoll)
    };
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    assert!(!offers(&app));
    assert!(requests(&app.apply(end(true))).is_empty());

    let mut app = app_with(poll(ME, ALWAYS, &counts(&[])));
    assert!(offers(&app));
    assert!(requests(&app.apply(end(false))).is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::EndPoll {
            channel_id: TEXT,
            message_id: POLL
        })
    );
    let (id, request) = one(&app.apply(end(true)));
    assert!(matches!(request, ApiRequest::EndPoll { .. }), "{request:?}");
    assert_eq!(app.chat.confirm, None);
    assert!(requests(&app.apply(end(true))).is_empty(), "once");
    app.apply(failed(id, "UNKNOWN"));
    assert_eq!(toast(&app), Some("The poll couldn't be ended. Try again."));

    one(&app.apply(end(true)));
    let mut ended = poll(ME, ALWAYS, &counts(&[]));
    ended["poll"]["expiry"] = json!(NOW);
    app.apply(api(ApiResult::Edited(Box::new(message(ended)))));
    assert!(model(&app).closed);
    assert!(!offers(&app));
}

#[test]
fn voters_page_and_ignore_answers_for_another_list() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[(1, 30, false)])));
    assert!(model(&app).can_see_voters);
    let open = |answer| {
        user(UserAction::OpenPollVoters {
            channel_id: TEXT,
            message_id: POLL,
            answer,
        })
    };
    let page = |answer, after, limit: u8, ids: std::ops::Range<u64>| {
        let users = ids
            .map(|id| {
                json!({"id": id.to_string(), "username": format!("u{id}"), "discriminator": "0000"})
            })
            .collect::<Vec<_>>();
        api(ApiResult::PollVoters {
            channel_id: TEXT,
            message_id: POLL,
            answer,
            after,
            limit,
            page: serde_json::from_value::<PollVoters>(json!({"users": users})).expect("page"),
        })
    };
    let request = |effects: &[Effect]| match one(effects).1 {
        ApiRequest::FetchPollVoters {
            answer,
            after,
            limit,
            ..
        } => (answer, after, limit),
        other => panic!("{other:?}"),
    };
    let count = |app: &App| app.chat.polls.voters.as_ref().expect("open").users.len();

    assert_eq!(request(&app.apply(open(2))), (2, None, 25));
    assert_eq!(request(&app.apply(open(1))), (1, None, 25));
    // The page of the list shown before.
    app.apply(page(2, None, 25, 100..101));
    assert_eq!(count(&app), 0);
    app.apply(page(1, None, 25, 100..125));
    assert_eq!(count(&app), 25);

    let more = || user(UserAction::LoadMorePollVoters);
    assert_eq!(request(&app.apply(more())), (1, Some(Snowflake(124)), 100));
    assert!(requests(&app.apply(more())).is_empty(), "one at a time");
    app.apply(page(1, Some(Snowflake(124)), 100, 124..130));
    assert_eq!(count(&app), 30);
    assert!(requests(&app.apply(more())).is_empty(), "that was all");

    app.apply(dispatch(
        "MESSAGE_DELETE",
        json!({"id": POLL.to_string(), "channel_id": TEXT.to_string()}),
    ));
    assert_eq!(app.chat.polls.voters, None);
}

#[test]
fn moderators_see_the_votes_of_some_anonymous_polls() {
    let mut value = poll(ADA, ALWAYS, &counts(&[(1, 1, false)]));
    value["poll"]["anonymous_voting"] = json!(true);
    value["poll"]["moderators_see_votes"] = json!(true);
    let mut app = app_with(value);
    assert!(model(&app).can_see_voters, "the owner has every permission");
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.guild.owner_id = ADA;
    let shown = model(&app);
    assert!(!shown.can_see_voters);
    assert_eq!(shown.privacy.expect("sent").0, PollPrivacy::Moderators);
}

#[test]
fn moderators_need_both_poll_snapshot_and_live_channel_permission() {
    let mut value = poll(ADA, ALWAYS, &counts(&[(1, 1, false)]));
    value["poll"]["anonymous_voting"] = json!(true);
    value["poll"]["moderators_see_votes"] = json!(true);
    let mut app = app_with(value);
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.guild.owner_id = ADA;
    let everyone = guild.roles.get_mut(&GUILD).expect("@everyone");
    everyone.permissions = Permissions::VIEW_CHANNEL | Permissions::SEE_VOTES_ON_ANONYMOUS_POLLS;
    assert!(model(&app).can_see_voters);

    let everyone = app
        .guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .roles
        .get_mut(&GUILD)
        .expect("@everyone");
    everyone.permissions &= !Permissions::SEE_VOTES_ON_ANONYMOUS_POLLS;
    assert!(!model(&app).can_see_voters);
}

#[test]
fn a_result_message_is_news_for_the_author_too() {
    let mut app = app_with(poll(ME, ALWAYS, &counts(&[(1, 2, false)])));
    app.apply(user(UserAction::SelectChannel(DM)));
    app.apply(dispatch("MESSAGE_CREATE", result_message(ME)));
    assert!(flaxative_core::read_state::has_unread_messages(&app, TEXT));

    let result = message(result_message(ME));
    assert_eq!(
        poll_summary(&result).as_deref(),
        Some("Poll closed: Lunch?")
    );
    let model = PollResultModel::of(&result).expect("a result");
    assert_eq!(model.title(), "Pizza");
    assert_eq!(model.subtitle().as_deref(), Some("Winning answer · 67%"));
    assert_eq!(
        poll_summary(&message(poll(ME, ALWAYS, &counts(&[])))).as_deref(),
        Some("Poll: Lunch?")
    );

    // Without a single winner, and without anything readable.
    let mut tie = result_message(ME);
    tie["embeds"][0]["fields"] = json!([
        {"name": "poll_question_text", "value": "Q", "inline": false},
        {"name": "victor_answer_votes", "value": "2", "inline": false},
        {"name": "total_votes", "value": "4", "inline": false},
    ]);
    let model = PollResultModel::of(&message(tie.clone())).expect("a result");
    assert_eq!(model.title(), "The results were tied");
    assert_eq!(model.subtitle().as_deref(), Some("Tied answers · 50% each"));
    tie["embeds"][0]["fields"] = json!([]);
    let model = PollResultModel::of(&message(tie.clone())).expect("a result");
    assert_eq!(
        (model.title(), model.subtitle()),
        ("There were no votes", None)
    );
    tie["embeds"] = json!([]);
    assert_eq!(PollResultModel::of(&message(tie)), None);
}

fn draft(question: &str, answers: &[&str]) -> PollCreate {
    PollCreate {
        question: PollQuestion {
            text: question.to_owned(),
        },
        answers: answers
            .iter()
            .map(|text| PollCreateAnswer {
                poll_media: PollMedia {
                    text: (*text).to_owned(),
                    emoji: None,
                },
            })
            .collect(),
        duration: PollCreate::DEFAULT_DURATION_HOURS,
        allow_multiselect: false,
        anonymous_voting: false,
        results_visibility: PollResultsVisibility::Always,
    }
}

fn send(app: &mut App, channel_id: Snowflake) -> Vec<fluxer_proto::models::SendMessageRequest> {
    app.apply(user(UserAction::SendPoll {
        channel_id,
        poll: Box::new(draft(" Lunch? ", &["Pizza", "  ", "Soup "])),
    }))
    .iter()
    .filter_map(|effect| match effect {
        Effect::Api {
            req: ApiRequest::SendRichMessage { request, .. },
            ..
        } => Some((**request).clone()),
        _ => None,
    })
    .collect()
}

#[test]
fn poll_reply_rechecks_late_known_webhook() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: POLL,
        mention: true,
    }));
    assert!(app.chat.composer.by_channel[&TEXT].reply.unwrap().mention);
    let mut replacement = message(poll(ADA, ALWAYS, &counts(&[])));
    replacement.webhook_id = Some(Snowflake(99));
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(replacement))));
    let requests = send(&mut app, TEXT);
    let [request] = requests.as_slice() else {
        panic!("{requests:?}");
    };
    assert_eq!(request.message_reference.as_ref().unwrap().message_id, POLL);
    assert!(!request.allowed_mentions.as_ref().unwrap().replied_user);
}

#[test]
fn posting_takes_the_reply_and_leaves_the_text() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: POLL,
        mention: false,
    }));
    app.apply(user(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: "unfinished".to_owned(),
        cursor: 10,
    }));
    let sent = send(&mut app, TEXT);
    let [request] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(request.content, "");
    assert_eq!(
        request.message_reference.as_ref().map(|r| r.message_id),
        Some(POLL)
    );
    assert_eq!(
        request.allowed_mentions.as_ref().map(|m| m.replied_user),
        Some(false)
    );
    assert_eq!(request.poll, Some(draft("Lunch?", &["Pizza", "Soup"])));
    let composer = &app.chat.composer.by_channel[&TEXT];
    assert_eq!(
        (composer.text.as_str(), composer.reply),
        ("unfinished", None)
    );

    // It shows while it is being sent, without votes to cast.
    let (_, pending) = app.messages.by_channel[&TEXT]
        .items
        .last_key_value()
        .expect("pending");
    let shown = poll_model(&app, &pending.message).expect("a poll");
    assert_eq!(shown.question, "Lunch?");
    assert_eq!(shown.status, "1 day left");
    assert!(!shown.can_vote && shown.privacy.is_none());
    let ids: Vec<u32> = shown.answers.iter().map(|answer| answer.id).collect();
    assert_eq!(ids, [1, 2]);
}

#[test]
fn where_polls_are_posted() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    assert_eq!(poll_block(&app, TEXT), None);
    assert_eq!(poll_block(&app, DM), None);
    assert_eq!(send(&mut app, DM).len(), 1);
    assert_eq!(poll_block(&app, Snowflake(7)), Some(PollBlock::Channel));

    // Slowmode, once a poll went out.
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.guild.owner_id = ADA;
    let everyone = guild.roles.get_mut(&GUILD).expect("@everyone");
    everyone.permissions = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
    assert_eq!(poll_block(&app, TEXT), Some(PollBlock::Permission));
    assert!(send(&mut app, TEXT).is_empty());

    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.roles.get_mut(&GUILD).expect("@everyone").permissions |= Permissions::SEND_POLLS;
    app.channels
        .by_id
        .get_mut(&TEXT)
        .expect("channel")
        .rate_limit_per_user = Some(30);
    assert_eq!(poll_block(&app, TEXT), None);
    assert_eq!(send(&mut app, TEXT).len(), 1);
    assert_eq!(poll_block(&app, TEXT), Some(PollBlock::Slowmode));
    assert!(send(&mut app, TEXT).is_empty());
}

#[test]
fn a_form_is_checked_before_it_goes() {
    let limits = ChatLimits::default();
    let check = |poll: &PollCreate| prepare_poll(poll, &limits).map(|_| ());
    assert_eq!(check(&draft(" ", &["a"])), Err(PollError::NoQuestion));
    assert_eq!(check(&draft("q", &[" ", ""])), Err(PollError::NoAnswers));
    assert_eq!(check(&draft(&"é".repeat(300), &["a"])), Ok(()));
    assert_eq!(
        check(&draft(&"é".repeat(301), &["a"])),
        Err(PollError::OverLimit)
    );
    assert_eq!(
        check(&draft("q", &["a".repeat(56).as_str()])),
        Err(PollError::OverLimit)
    );
    assert_eq!(check(&draft("q", &["a"; 11])), Err(PollError::OverLimit));
    let mut long = draft("q", &["a"]);
    long.duration = 769;
    assert_eq!(check(&long), Err(PollError::OverLimit));

    let labels = [1, 4, 24, 72, 168].map(duration_label);
    assert_eq!(labels, ["1 hour", "4 hours", "1 day", "3 days", "1 week"]);
}

#[test]
fn logging_out_forgets_the_votes_on_their_way() {
    let mut app = app_with(poll(ADA, ALWAYS, &counts(&[])));
    let id = sent_vote(&app.apply(vote(&[1])), &[1]);
    app.apply(user(UserAction::Logout));
    assert_eq!(app.chat.polls, flaxative_core::chat::Polls::default());
    assert!(requests(&app.apply(voted(&[1]))).is_empty());
    assert!(requests(&app.apply(failed(id, "POLL_EXPIRED"))).is_empty());
    assert!(toast(&app).is_none());
}
