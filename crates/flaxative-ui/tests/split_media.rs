//! A second visible message list (the right split pane) requests the same media the rendered
//! list draws, through the one window image cache; a hidden narrow pane asks for none.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use flaxative_core::client::AccountKey;
use flaxative_core::desktop_tabs::DesktopTabs;
use flaxative_ui::Local;
use flaxative_ui::images::{
    DEFAULT_MAX_BYTES, ImageError, ImageLoader, ImageState, Images, LoadedImage,
};
use flaxative_ui::screens::main::{self, composer, media, messages};
use flaxative_ui::widgets::message_content::MediaPolicy;
use flaxative_ui::widgets::message_content::attachments::{self, Ctx};
use fluxer_proto::{Message, Snowflake};
use iced::futures::future::BoxFuture;
use serde_json::Value;
use url::Url;

mod common;
use common::{GENERAL, app_with_history};

const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");

fn image_message() -> Message {
    let history: Value = serde_json::from_str(HISTORY).expect("text chat fixture");
    let value = history["messages"]
        .as_array()
        .expect("message list")
        .iter()
        .find(|message| message["content"] == "3 images")
        .expect("three-image message")
        .clone();
    serde_json::from_value(value).expect("message")
}

#[derive(Default)]
struct Recorder(Mutex<Vec<Url>>);

impl ImageLoader for Recorder {
    fn load(&self, url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        self.0.lock().expect("recorded loads").push(url);
        Box::pin(async { Err(ImageError("test loader".to_owned())) })
    }
}

#[test]
fn visible_split_message_view_requests_media_once_and_hidden_pane_requests_none() {
    let message = image_message();
    let app = app_with_history(vec![message.clone()]);
    let mut split_state = messages::State::default();
    split_state.sync_to(&app, Some(GENERAL));
    let mut local = Local::default();

    let mut tabs = DesktopTabs::default();
    let left = tabs
        .open(AccountKey::FIRST, Snowflake(1))
        .expect("left tab");
    let right = tabs.open(AccountKey::FIRST, GENERAL).expect("right tab");
    assert!(tabs.open_split(left, right));
    assert!(!media::split_right_visible(&tabs));
    tabs.enabled = true;
    assert!(media::split_right_visible(&tabs));
    tabs.split_is_narrow = true;
    tabs.split_narrow_right = false;
    assert!(!media::split_right_visible(&tabs));
    tabs.split_narrow_right = true;
    assert!(media::split_right_visible(&tabs));

    let (still, animated) = media::split_messages_wanted(
        &app,
        GENERAL,
        &split_state,
        media::split_right_visible(&tabs),
    );
    let ctx = Ctx {
        revealed: split_state.revealed_attachments(),
        now_unix: split_state.now_unix,
        policy: MediaPolicy::default(),
    };
    let model = attachments::model(&app, &message, &ctx);
    let (expected, _) = attachments::wanted(&model, attachments::gifs_play(&app, false));
    assert!(
        !expected.is_empty(),
        "fixture has rendered image attachments"
    );
    assert!(expected.iter().all(|url| still.contains(url)));

    tabs.split_narrow_right = false;
    let (hidden_still, hidden_animated) = media::split_messages_wanted(
        &app,
        GENERAL,
        &split_state,
        media::split_right_visible(&tabs),
    );
    assert!(hidden_still.is_empty());
    assert!(hidden_animated.is_empty());
    assert!(
        media::split_messages_wanted(&app, Snowflake(99), &split_state, true)
            .0
            .is_empty()
    );

    let urls: HashSet<_> = still.iter().chain(&animated).cloned().collect();
    let loader = Arc::new(Recorder::default());
    local.media.images = Images::with_budget(loader.clone(), DEFAULT_MAX_BYTES);
    let _ = local.media.images.request_all(urls.iter());
    assert_eq!(loader.0.lock().expect("recorded loads").len(), urls.len());
    assert!(
        urls.iter()
            .all(|url| local.media.images.state(url) == ImageState::Loading)
    );
    // A redraw includes the same demand but reuses the existing loading/cache entry.
    let _ = local.media.images.request_all(urls.iter());
    assert_eq!(loader.0.lock().expect("recorded loads").len(), urls.len());

    // Layout and draw the real second message view with the same shared image store.
    let rendered = messages::view_channel_with_list_id(
        &app,
        &split_state,
        Some(&local.media),
        GENERAL,
        &composer::options(&app, GENERAL),
        "split-test-composer",
        "split-test-message-list",
    )
    .map(|message| {
        flaxative_ui::UiMessage::Main(main::Message::SplitMessages { tab_id: 2, message })
    });
    let image = flaxative_ui::testing::Offscreen::tiny_skia().render(rendered, (900, 600));
    assert_eq!((image.width(), image.height()), (900, 600));
}
