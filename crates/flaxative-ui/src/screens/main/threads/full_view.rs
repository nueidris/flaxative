//! The thread full view (Text chat spec §18.2.5): a thread opened from the sidebar, with
//! Shift, from the panel's "Open in full view", a `<#thread>` link or a jump is the selected
//! channel. The middle of the screen is then the ordinary message view of the thread
//! ([`messages`](crate::screens::main::messages)), with the thread's welcome section, its
//! starter message and the composer notices, and the header is the [`crumb`](super::crumb)
//! one. Over the screen go the thread's popouts and modals: the [browser](super::browser),
//! the [members](super::members) popout, the [menu](super::menu), the
//! [settings](super::settings) modal and the thread confirms; the side panel opens them too.

use flaxative_core::App;
use flaxative_core::chat::thread_admin::{ThreadNotice, WelcomeModel};
use fluxer_proto::Snowflake;
use iced::widget::{container, responsive};
use iced::{Fill, Padding, Rectangle};

use super::{State, browser, crumb, members, menu, notices, settings, welcome};
use crate::Element;
use crate::screens::main::media;
use crate::screens::main::spaces::Spaces;
use crate::theme::DARK;

/// What the full view of the selected thread shows, as plain data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullViewModel {
    pub thread_id: Snowflake,
    pub header: crumb::CrumbModel,
    /// The thread's loaded messages, oldest first.
    pub messages: Vec<Snowflake>,
    /// The welcome section, once the history reaches the thread's start.
    pub welcome: Option<WelcomeModel>,
    pub notice: Option<ThreadNotice>,
    /// The composer shows (not while a locked notice replaces it).
    pub composer: bool,
}

/// The full view, when the selected channel is a thread the store knows.
#[must_use]
pub fn model(app: &App) -> Option<FullViewModel> {
    let header = crumb::model(app)?;
    let thread_id = header.thread_id;
    let loaded = app.messages.by_channel.get(&thread_id);
    let mut messages: Vec<Snowflake> = loaded
        .map(|loaded| loaded.items.keys().copied().collect())
        .unwrap_or_default();
    messages.sort_unstable();
    let welcome = loaded
        .filter(|loaded| loaded.reached_start)
        .and_then(|_| welcome::model(app, thread_id));
    let notice = notices::model(app, thread_id);
    Some(FullViewModel {
        thread_id,
        header,
        messages,
        welcome,
        notice,
        composer: !notice.is_some_and(ThreadNotice::hides_composer),
    })
}

/// Where a popout opened from `anchor` (window coordinates) goes in a window of `window`:
/// under it, right edges aligned (`position="bottom-end"`, 8 px away), kept inside the
/// window. `spaces` are those of the screen.
fn bottom_end<'a, M: 'a>(
    content: Element<'a, M>,
    anchor: Option<Rectangle>,
    window: iced::Size,
    spaces: Spaces,
) -> Element<'a, M> {
    let (top, right) = match anchor {
        Some(anchor) => (
            anchor.y + anchor.height + 8.0,
            (window.width - anchor.x - anchor.width).max(8.0),
        ),
        // "See all threads": under the header, at its right end.
        None => (
            spaces.over_content() + DARK.layout.header_height + 8.0,
            spaces.after_content() + 16.0,
        ),
    };
    // The card takes the clicks on it; the rest reaches the backdrop under it.
    container(iced::widget::opaque(content))
        .width(Fill)
        .height(Fill)
        .align_right(Fill)
        .padding(Padding {
            top,
            right,
            ..Padding::ZERO
        })
        .into()
}

/// `screen` with the threads' popouts, menu, modals and confirms that are open over it.
pub fn over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    now_unix: i64,
    spaces: Spaces,
    wrap: impl Fn(super::Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    use crate::widgets::covered::alone;
    let mut screen = screen;
    if let Some(model) = browser::model(app) {
        let anchor = state.browser_anchor;
        let on = wrap.clone();
        let popout = responsive(move |size| {
            let width = browser::WIDTH.min(size.width - 32.0);
            let height = browser::HEIGHT.min(size.height - DARK.layout.header_height - 32.0);
            let names = media::name_images(app, media);
            let card = browser::view(&model, now_unix, (width, height), names.as_ref()).map({
                let on = on.clone();
                move |message| on(super::Message::Browser(message))
            });
            bottom_end(card, anchor, size, spaces)
        });
        screen = backdrop(
            screen,
            popout.into(),
            wrap(super::Message::Browser(browser::Message::Close)),
        );
    } else {
        // Each layer a stack, open or not (#552).
        screen = alone(screen);
    }
    if let Some(thread) = app.chat.threads.members_open {
        let groups = members::model(app, thread);
        let anchor = state.members_anchor;
        let on = wrap.clone();
        let popout = responsive(move |size| {
            let card = members::view(app, thread, &groups, media).map({
                let on = on.clone();
                move |message| on(super::Message::Members(message))
            });
            bottom_end(card, anchor, size, spaces)
        });
        screen = backdrop(
            screen,
            popout.into(),
            wrap(super::Message::Members(members::Message::Close)),
        );
    } else {
        screen = alone(screen);
    }
    if let Some(open) = &state.menu {
        let on = wrap.clone();
        screen = menu::over(screen, app, open, move |message| {
            on(super::Message::Menu(message))
        });
    } else {
        screen = alone(screen);
    }
    if let Some(form) = &state.settings {
        let on = wrap.clone();
        screen = settings::over(screen, form, move |message| {
            on(super::Message::Settings(message))
        });
    } else {
        screen = alone(screen);
    }
    if let Some(confirm) = menu::confirm(app) {
        let on = wrap.clone();
        screen = menu::confirm_over(screen, &confirm, move |message| {
            on(super::Message::Menu(message))
        });
    } else {
        screen = alone(screen);
    }
    screen
}

/// `screen` with `popout` over it and a backdrop that sends `close` on a click elsewhere.
fn backdrop<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    popout: Element<'a, M>,
    close: M,
) -> Element<'a, M> {
    iced::widget::stack![
        // Nothing of the screen under the popout floats over it (#660).
        crate::widgets::covered::covered(screen),
        iced::widget::mouse_area(iced::widget::space().width(Fill).height(Fill))
            .on_press(close.clone())
            .on_right_press(close),
        popout,
    ]
    .into()
}
