//! A reaction pill's tooltip under a picture (#bug: "I cannot see who put the reactions on
//! an image"): resting on the pill opens the card over the picture, asks the store for the
//! first three reactors (`ReactionTooltip.tsx:69-89`, `getReactions(…, {limit: 3})`), shows
//! the spinner meanwhile and the names once they are in; the pill counts as hovered while
//! the pointer is on it or on the card, so its animated emoji plays
//! (`MessageReactions.tsx:142`). The widgets run through iced's widget protocol with the
//! software renderer: no window, no GPU.

use std::time::{Duration, Instant};

use flaxative_core::{ApiRequest, ApiResult, App, CoreEvent, Effect};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, Message, messages};
use flaxative_ui::widgets::message_content::reactions;
use fluxer_proto::models::ReactionUsersPage;
use fluxer_proto::{Message as ProtoMessage, ReactionEmoji, Snowflake};
use iced::{Event, Point, Rectangle, mouse, window};
use serde_json::json;

mod common;
use common::{ADA, GENERAL, app_with_history};

mod headless;
use headless::Harness;

const PICTURE: u64 = 1_554_260_000_000_000_100;
const PARROT: Snowflake = Snowflake(1_554_247_000_000_000_002);
const REACTION_USERS: &str = include_str!("../../../fixtures/rest/reaction_users.json");

/// ada's picture with two reactions: the animated partyparrot (5) and 🎉 (2).
fn picture_message() -> ProtoMessage {
    serde_json::from_value(json!({
        "id": PICTURE.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": [{
            "id": "1554260000000000101",
            "filename": "photo.jpg",
            "content_type": "image/jpeg",
            "size": 364_500,
            "url": "https://fluxer.forked.io/media/attachments/1/2/photo.jpg",
            "proxy_url": "https://fluxer.forked.io/media/attachments/1/2/photo.jpg",
            "width": 1080,
            "height": 1350,
            "flags": 0
        }],
        "reactions": [
            {"emoji": {"id": PARROT.to_string(), "name": "partyparrot", "animated": true}, "count": 5},
            {"emoji": {"id": null, "name": "🎉"}, "count": 2}
        ]
    }))
    .expect("a picture message")
}

fn parrot() -> ReactionEmoji {
    ReactionEmoji {
        id: Some(PARROT),
        name: "partyparrot".to_owned(),
        animated: true,
    }
}

/// The messages the main screen published, handed to it as the shell does; the store's
/// reactor fetches are returned.
fn update_all(local: &mut Local, app: &mut App, published: Vec<Message>) -> Vec<ApiRequest> {
    let mut requests = Vec::new();
    for message in published {
        for action in main::update(local, message, app) {
            for effect in app.apply(CoreEvent::User(action)) {
                if let Effect::Api {
                    req: req @ ApiRequest::FetchReactionUsers { .. },
                    ..
                } = effect
                {
                    requests.push(req);
                }
            }
        }
    }
    requests
}

fn is_parrot_hover(message: &Message, hovering: bool) -> bool {
    matches!(
        message,
        Message::Messages(messages::Message::Reactions {
            message: id,
            event: reactions::Message::Hover { emoji, hovering: h },
        }) if *id == Snowflake(PICTURE) && emoji.id == Some(PARROT) && *h == hovering
    )
}

#[test]
fn tooltip_over_a_picture_names_who_reacted() {
    let mut app = app_with_history(vec![picture_message()]);
    // "Play animated emoji" off: the pill plays only while hovered.
    // The account's settings as shown (the one source, Settings plan Task 19).
    app.apply(flaxative_core::CoreEvent::User(
        flaxative_core::UserAction::Settings(flaxative_core::settings::SettingsAction::Write(
            Box::new(fluxer_proto::models::UserSettingsPatch {
                animate_emoji: Some(false),
                ..Default::default()
            }),
        )),
    ));
    let mut local = Local::default();
    let mut harness = Harness::new();

    // Find the partyparrot pill: sweep the cursor until the pill says it is hovered.
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let mut found = None;
    'sweep: for y in (40u16..590).rev().step_by(3) {
        for x in (60u16..700).step_by(3) {
            let at = Point::new(f32::from(x), f32::from(y));
            let published = harness.event(
                &mut frame,
                at,
                &Event::Mouse(mouse::Event::CursorMoved { position: at }),
            );
            if published
                .iter()
                .any(|message| is_parrot_hover(message, true))
            {
                found = Some((at, published));
                break 'sweep;
            }
        }
    }
    let (pill, entered) = found.expect("the partyparrot pill is on screen under the picture");
    let right = harness.event(&mut frame, pill,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)));
    assert!(matches!(right.as_slice(), [Message::Messages(messages::Message::Reactions {
        event: reactions::Message::Context(PARROT, _), ..
    })]), "one custom menu, no row menu or reaction toggle: {right:?}");
    let mut probe = Local::default();
    for event in right {
        assert!(main::update(&mut probe, event, &app).is_empty());
    }
    assert!(matches!(probe.account.menus.open.map(|o| o.target),
        Some(main::menus::Target::Reaction(_))));
    let tree = frame.into_tree();

    // Hovering the pill plays its emoji.
    assert!(update_all(&mut local, &mut app, entered).is_empty());
    assert_eq!(
        local
            .media
            .hovered_reaction(Snowflake(PICTURE))
            .map(|(id, _)| id),
        Some(PARROT)
    );
    let (_, animated) = main::media::wanted(&main::model(&app), &app, &local);
    assert!(
        animated
            .iter()
            .any(|url| url.as_str().contains(&PARROT.to_string())),
        "the hovered pill's animated emoji is asked for: {animated:?}"
    );

    // After the delay the card opens and asks for the first three reactors.
    let model = main::model(&app);
    let mut frame = harness.frame_after(
        main::view(&model, &main::RailModel::solo(&app), &local, &app),
        tree,
    );
    let opened = harness.event(
        &mut frame,
        pill,
        &Event::Window(window::Event::RedrawRequested(
            Instant::now() + reactions::TOOLTIP_DELAY + Duration::from_millis(50),
        )),
    );
    assert!(
        opened.iter().any(|message| matches!(
            message,
            Message::Messages(messages::Message::Reactions {
                event: reactions::Message::TooltipOpened(emoji),
                ..
            }) if emoji.id == Some(PARROT)
        )),
        "{opened:?}"
    );
    let tree = frame.into_tree();
    let requests = update_all(&mut local, &mut app, opened);
    assert!(
        matches!(
            requests.as_slice(),
            [ApiRequest::FetchReactionUsers { message_id, limit: 3, after: None, .. }]
                if *message_id == Snowflake(PICTURE)
        ),
        "{requests:?}"
    );

    // While they are on their way: the card is open over the picture with the spinner.
    let model = main::model(&app);
    let mut frame = harness.frame_after(
        main::view(&model, &main::RailModel::solo(&app), &local, &app),
        tree,
    );
    let shown = harness.overlay(&mut frame).expect("the card is open");
    assert!(
        !shown.iter().any(|(text, _)| text.contains("reacted by")),
        "{shown:?}"
    );
    let tree = frame.into_tree();

    // The page is in: the card names them, above the pill.
    let page: ReactionUsersPage = serde_json::from_str(REACTION_USERS).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::ReactionUsers {
        channel_id: GENERAL,
        message_id: Snowflake(PICTURE),
        emoji: parrot(),
        after: None,
        limit: 3,
        page,
    }));
    let model = main::model(&app);
    let mut frame = harness.frame_after(
        main::view(&model, &main::RailModel::solo(&app), &local, &app),
        tree,
    );
    let shown = harness.overlay(&mut frame).expect("the card is still open");
    let (text, bounds): &(String, Rectangle) = shown
        .iter()
        .find(|(text, _)| text.contains("reacted by"))
        .unwrap_or_else(|| panic!("the names are shown: {shown:?}"));
    assert!(
        text.starts_with(":partyparrot: reacted by ")
            && text.ends_with("and 3 others")
            && text.contains("bob"),
        "{text}"
    );
    assert!(
        bounds.y + bounds.height <= pill.y,
        "{bounds:?} above {pill:?}"
    );
    assert!(
        shown
            .iter()
            .any(|(text, _)| text == reactions::CLICK_TO_VIEW_ALL)
    );

    // Onto the card (over the picture): it stays open and the pill stays hovered.
    let onto = Point::new(bounds.center_x(), bounds.center_y());
    let moved = harness.event(
        &mut frame,
        onto,
        &Event::Mouse(mouse::Event::CursorMoved { position: onto }),
    );
    assert!(
        !moved.iter().any(|message| is_parrot_hover(message, false)),
        "{moved:?}"
    );
    assert!(harness.overlay(&mut frame).is_some());

    // Away from both: the card closes and the pill is no longer hovered.
    let away = Point::new(880.0, 20.0);
    let left = harness.event(
        &mut frame,
        away,
        &Event::Mouse(mouse::Event::CursorMoved { position: away }),
    );
    assert!(
        left.iter().any(|message| is_parrot_hover(message, false)),
        "{left:?}"
    );
    drop(frame);
    update_all(&mut local, &mut app, left);
    assert_eq!(local.media.hovered_reaction(Snowflake(PICTURE)), None);
    let (_, animated) = main::media::wanted(&main::model(&app), &app, &local);
    assert!(
        !animated
            .iter()
            .any(|url| url.as_str().contains(&PARROT.to_string())),
        "{animated:?}"
    );

    // Opening it again at the same count asks nothing more.
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let mut published: Vec<Message> = harness.event(
        &mut frame,
        pill,
        &Event::Mouse(mouse::Event::CursorMoved { position: pill }),
    );
    published.extend(harness.event(
        &mut frame,
        pill,
        &Event::Window(window::Event::RedrawRequested(
            Instant::now() + reactions::TOOLTIP_DELAY + Duration::from_millis(50),
        )),
    ));
    drop(frame);
    assert!(update_all(&mut local, &mut app, published).is_empty());
}

#[test]
fn reaction_menu_rechecks_identity_and_membership() {
    use main::menus::{self, Message as Menu, Target};
    use flaxative_core::{Auth, IdKind, UserAction};
    let mut app = app_with_history(vec![picture_message()]);
    app.chat.expressions.guild_emojis.clear();
    let open = |app: &App| {
        let mut local = Local::default();
        let event = Message::Messages(messages::Message::Reactions {
            message: Snowflake(PICTURE),
            event: reactions::Message::Context(PARROT, Point::ORIGIN),
        });
        assert!(main::update(&mut local, event, app).is_empty());
        let Target::Reaction(target) = local.account.menus.open.as_ref().unwrap().target
            else { panic!("expected emoji menu") };
        (local, target)
    };
    let instance = app.session.instance.to_string();
    let (mut local, target) = open(&app);
    let model = menus::model(&app, Target::Reaction(target));
    assert!(matches!(menus::action_at(&model, 0, None),
        Some((_, UserAction::CopyId(IdKind::Emoji, PARROT)))));
    assert!(matches!(menus::action_at(&model, 1, None),
        Some((_, UserAction::CopyEmojiUrl(PARROT, true)))));
    assert_eq!(model.groups[0].len(), 2);
    let pick = |target, key: &'static str| Message::Menus(
        Menu::PickEmoji(target, instance.clone(), key.into()));
    // A generic stale row index cannot bypass the scoped reaction action.
    assert!(main::update(&mut local, Message::Menus(Menu::Pick(0)), &app).is_empty());
    assert!(main::update(&mut local, pick(target, "emoji-add"), &app).is_empty());

    app.chat.expressions.guild_emojis.insert(common::GUILD, vec![
        serde_json::from_value(json!({"id": PARROT.to_string(), "name": "partyparrot",
            "animated": true})).unwrap()
    ]);
    app.chat.expressions.favorite_emojis.clear();
    let (mut local, target) = open(&app);
    assert!(matches!(main::update(&mut local, pick(target, "emoji-add"), &app).as_slice(),
        [UserAction::ToggleFavoriteEmoji(_)]));
    let (mut local, target) = open(&app);
    app.chat.expressions.guild_emojis.clear();
    assert!(main::update(&mut local, pick(target, "emoji-add"), &app).is_empty());
    let (mut local, target) = open(&app);
    app.session.auth = Auth::LoggedOut { error: None };
    assert!(main::update(&mut local, pick(target, "emoji-id"), &app).is_empty());
}

#[test]
fn reaction_emoji_animate_with_the_setting() {
    let app = app_with_history(vec![picture_message()]);
    let local = Local::default();
    let parrot_url = |app: &App| {
        main::media::wanted(&main::model(app), app, &local)
            .1
            .iter()
            .any(|url| url.as_str().contains(&PARROT.to_string()))
    };
    // "Play animated emoji" defaults to on: the pill plays without a hover.
    assert!(parrot_url(&app));
    let mut off = app;
    // The account's settings as shown (the one source, Settings plan Task 19).
    off.apply(flaxative_core::CoreEvent::User(
        flaxative_core::UserAction::Settings(flaxative_core::settings::SettingsAction::Write(
            Box::new(fluxer_proto::models::UserSettingsPatch {
                animate_emoji: Some(false),
                ..Default::default()
            }),
        )),
    ));
    assert!(!parrot_url(&off));

    assert!(reactions::animates(true, false));
    assert!(reactions::animates(false, true));
    assert!(!reactions::animates(false, false));
}
