//! [`MachineRuntime`]: what the whole client is served by, once, whatever the accounts
//! (multi-instance spec §5.3, plan Task 13): voice and the audio engine, capture, the camera,
//! the desktop's services, the video players, stream previews, the updater, the desktop
//! shell, global shortcuts, the overlay, game detection, streaming privacy's detector, the
//! status API and the notifier.
//!
//! A machine effect (`flaxative_core::effect_scope` says `Scope::Machine`) is executed here
//! once ([`MachineRuntime::execute`]). Those that need an account (the REST client of the
//! clipboard and the file dialogs, a video's URL refresher, the diagnostics text's answer, a
//! machine settings write and its answer) use the link of the account the effect came from
//! (dropped when it has none), or the shown account's for a machine event's effect.
//!
//! Across accounts (plan Task 29): a call's tokens and its voice state (op 4) are its
//! owner's: they travel in the owner's `VoiceCommand`s and `SendGateway` effects, which the
//! owner's link sends; the voice session's room events go back to the account in the call
//! (the executor's `to_the_call`), and the camera's publishing and a device share's target
//! follow that account too. A notification goes to the notifier with the account it is of,
//! and its click comes back for that account. The video players fetch from the union of
//! every account's media origins without a token; an expired URL is re-signed through the
//! link of the account that opened it, with that account's token only.

use std::sync::Arc;

use flaxative_core::voice::CaptureTarget;
use flaxative_core::{
    AccountKey, ApiResult, App, Client, CoreEvent, Effect, Notification, selectors,
};
use secrecy::SecretString;
use tokio::sync::mpsc;

use crate::account_link::{AccountLink, AccountLinks};
use crate::camera_rt::CameraRuntime;
use crate::capture_rt::CaptureRuntime;
use crate::desktop_rt::DesktopRuntime;
use crate::games_rt::GamesRuntime;
use crate::media_rt::MediaRuntime;
use crate::origins::AllowedOrigins;
use crate::overlay_rt::OverlayRuntime;
use crate::preview_rt::Previews;
use crate::shell_rt::ShellRuntime;
use crate::shortcuts_rt::ShortcutsRuntime;
use crate::streamer_rt::StreamerRuntime;
use crate::update_rt::UpdateRuntime;
use crate::voice_rt::VoiceRuntime;
use flaxative_core::MediaUrls;
use flaxative_status_api::StatusApi;
use flaxative_ui::images::ImageLoader;

/// What the machine's effects of one event are executed with, taken from the client as the
/// event left it ([`MachineRuntime::before_effects`]).
#[derive(Clone, Copy, Debug)]
struct EffectContext {
    /// The account shown: an effect that names no account is answered through its link.
    shown: AccountKey,
    /// The box and rate a device share captures at (`device_share_target`).
    share_target: CaptureTarget,
    /// "Output volume" of Voice & Video, for the engine's sounds.
    output_volume: u8,
    /// The window has the keyboard focus (`MachineUi::window_focused`, which the UI reports):
    /// a raise of a focused window never asks for attention (#941).
    window_focused: bool,
}

/// The machine's runtimes, once per client.
pub(crate) struct MachineRuntime {
    pub(crate) voice: VoiceRuntime,
    pub(crate) capture: CaptureRuntime,
    /// The camera list and the audio input list the capture devices were last paired over
    /// (Capture card spec §5.1); `None` before the first pairing.
    pub(crate) paired: Option<PairingLists>,
    /// The camera; closed by the shutdown before anything that can wait, and when dropped.
    pub(crate) camera: CameraRuntime,
    pub(crate) desktop: DesktopRuntime,
    pub(crate) media: MediaRuntime,
    pub(crate) previews: Previews,
    pub(crate) update: UpdateRuntime,
    /// An `Apply` was prepared: the loop ends, and the install of that version (relaunching
    /// or not) runs after the shutdown.
    pub(crate) exit_for_update: Option<(fluxer_proto::update::ReleaseVersion, bool)>,
    /// The desktop shell's tray, autostart, badge and single-instance channel.
    pub(crate) shell: ShellRuntime,
    /// Global shortcuts' back end and the recorder's capture.
    pub(crate) shortcuts: ShortcutsRuntime,
    /// The in-game overlay's thread.
    pub(crate) overlay: OverlayRuntime,
    /// Game detection's thread.
    pub(crate) games: GamesRuntime,
    /// Streaming privacy's detector thread (Settings plan Task 21).
    pub(crate) streamer: StreamerRuntime,
    /// Read aloud's speech threads (read aloud plan Task 13).
    pub(crate) speech: crate::speech_rt::SpeechRt,
    pub(crate) status: Option<Arc<StatusApi>>,
    /// The "Companion apps" switch and token the status API was last given.
    pub(crate) status_settings: Option<(bool, String)>,
    /// "Let companion apps control your voice" as the status API was last given it.
    pub(crate) status_control: Option<bool>,
    /// Each notification with the account it is of: its click comes back to that account.
    pub(crate) notify_tx: mpsc::UnboundedSender<(AccountKey, Notification)>,
    /// The image cache (`flaxative-platform`'s), which `Effect::ForgetMedia` empties of a
    /// picture; the UI's image map follows it (`Images::sync_forgotten`).
    images: Option<Arc<dyn ImageLoader>>,
    context: EffectContext,
    /// The activation token of the event whose effects run (a tray or notification click):
    /// its first raise of the window raises it with the token (#941). Set and cleared around
    /// the event by the executor.
    pub(crate) activation: Option<flaxative_core::shell::ActivationToken>,
}

/// Everything [`MachineRuntime::new`] puts together.
pub(crate) struct MachineParts {
    pub(crate) voice: VoiceRuntime,
    pub(crate) capture: CaptureRuntime,
    pub(crate) camera: CameraRuntime,
    pub(crate) desktop: DesktopRuntime,
    pub(crate) media: MediaRuntime,
    pub(crate) previews: Previews,
    pub(crate) update: UpdateRuntime,
    pub(crate) shell: ShellRuntime,
    pub(crate) shortcuts: ShortcutsRuntime,
    pub(crate) overlay: OverlayRuntime,
    pub(crate) games: GamesRuntime,
    pub(crate) streamer: StreamerRuntime,
    pub(crate) speech: crate::speech_rt::SpeechRt,
    pub(crate) status: Option<Arc<StatusApi>>,
    /// Each notification with the account it is of: its click comes back to that account.
    pub(crate) notify_tx: mpsc::UnboundedSender<(AccountKey, Notification)>,
    /// The image cache, for `Effect::ForgetMedia`.
    pub(crate) images: Option<Arc<dyn ImageLoader>>,
}

impl MachineRuntime {
    /// The machine's runtimes for `client`.
    pub(crate) fn new(parts: MachineParts, client: &Client) -> Self {
        let MachineParts {
            voice,
            capture,
            camera,
            desktop,
            media,
            previews,
            update,
            shell,
            shortcuts,
            overlay,
            games,
            streamer,
            speech,
            status,
            notify_tx,
            images,
        } = parts;
        Self {
            voice,
            capture,
            paired: None,
            camera,
            desktop,
            media,
            previews,
            update,
            exit_for_update: None,
            shell,
            shortcuts,
            overlay,
            games,
            streamer,
            speech,
            status,
            status_settings: None,
            status_control: None,
            notify_tx,
            images,
            context: EffectContext::of(client),
            activation: None,
        }
    }

    /// Before an event's effects run: the stream previews, the camera's publishing and list
    /// and the capture's capabilities follow the client as the event left it.
    /// `logged_in_before`: whether the account shown was logged in before the event.
    pub(crate) fn before_effects(&mut self, client: &Client, logged_in_before: bool) {
        self.context = EffectContext::of(client);
        self.previews
            .set_disabled(client.machine().voice.settings.disable_stream_previews);
        // Before the effects: an `UnpublishCamera` among them finds the frames already
        // stopped, a confirmation lets them through from now on. The camera is published in
        // the call, whichever account is in front (multi-instance spec §8).
        self.camera
            .set_published(call_app(client).voice.camera.is_published());
        let app = &client.shown().app;
        // The store takes the camera list only while an account is logged in: it is listed
        // again (opening nothing) when one is.
        if !logged_in_before && app.session.user().is_some() {
            self.camera
                .execute(flaxative_core::voice::camera::CameraCommand::List);
            // So is the capture's lack of an in-app picker (Capture card plan, Task 7).
            self.capture.report_capabilities();
        }
    }

    /// Gives the video players every account's media hosts (spec §5.3: their union).
    pub(crate) fn set_media_hosts(&self, links: &AccountLinks) {
        let origins = AllowedOrigins::union(links.values().map(AccountLink::media_origins));
        self.media.set_media_hosts(&origins.urls());
    }

    /// Pairs the capture devices with the audio inputs again when the camera list or the
    /// audio input list changed (Capture card spec §5.1). Nothing is sent before either list
    /// has something in it; pairing opens nothing.
    /// Both lists are the machine's, whichever account is shown or in the call (finding 4
    /// of the branch review: an account being added has no list of its own to re-pair with).
    pub(crate) fn follow_device_lists(&mut self, machine: &flaxative_core::Machine) {
        let lists = PairingLists::of(machine);
        if self.paired.as_ref() == Some(&lists)
            || (self.paired.is_none() && lists.videos.is_empty() && lists.inputs.is_empty())
        {
            return;
        }
        self.capture
            .pair(lists.videos.clone(), lists.inputs.clone());
        self.paired = Some(lists);
    }

    /// Executes one machine effect, once. `from` is the account the effect came from
    /// (`None`: a machine event's); an effect that needs an account uses `from`'s link (none
    /// when `from` has none: dropped), a machine event's the shown account's. `Update(Apply)`, `Shell(Quit)` and `Shell(Restart)` end the
    /// runtime's loop and are the executor's.
    pub(crate) fn execute(
        &mut self,
        from: Option<AccountKey>,
        effect: Effect,
        links: &mut AccountLinks,
    ) {
        match effect {
            // A notification is of the account whose event raised it; one a machine event
            // raised (none does today) is the shown account's.
            Effect::Notify(notification) => {
                let key = from.unwrap_or(self.context.shown);
                if self.notify_tx.send((key, notification)).is_err() {
                    tracing::debug!("the notifier has stopped; a notification was not shown");
                }
            }
            Effect::OpenUrl(url) => self.desktop.open_link(&url),
            Effect::Voice(command) => self.voice.execute_voice(command),
            Effect::Audio(command) => self
                .voice
                .execute_audio(command, self.context.output_volume),
            Effect::Capture(command) => self.capture.execute(command, self.context.share_target),
            Effect::Camera(command) => self.camera.execute(command),
            Effect::Clipboard(write) => {
                let Some(link) = self.link(from, links) else {
                    return;
                };
                let client = link.api_client(None);
                self.desktop.clipboard(write, client);
            }
            Effect::OpenFileDialog(dialog) => {
                let Some(link) = self.link(from, links) else {
                    return;
                };
                let client = link.api_client(None);
                self.desktop.dialog(dialog, client);
            }
            // `MediaCommand`'s `Debug` (in `log_effect`) leaves the signed URL out.
            Effect::Media(command) => {
                let refresh = if matches!(command, flaxative_core::chat::MediaCommand::Open { .. })
                {
                    self.link(from, links).map(AccountLink::url_refresher)
                } else {
                    None
                };
                self.media.execute(command, refresh);
            }
            Effect::Update(command) => self.update.execute(command),
            Effect::Window(command) => {
                let command = if matches!(
                    command,
                    flaxative_core::WindowCommand::Raise | flaxative_core::WindowCommand::Show
                ) {
                    crate::shell_rt::with_token(command, self.activation.take())
                } else {
                    command
                };
                self.shell.window_command(&command);
                // On Wayland the token goes to the compositor before the window hears the
                // command; an unfocused window that cannot be raised asks for attention.
                let raised = self.shell.raise(&command, self.context.window_focused);
                self.desktop.window(command);
                if raised == crate::shell_rt::Raised::Attention {
                    self.desktop
                        .window(flaxative_core::WindowCommand::Attention);
                }
            }
            Effect::Shell(flaxative_core::shell::ShellCommand::Shortcuts(command)) => {
                self.shortcuts.execute(command);
            }
            Effect::Shell(command) => self.shell.execute(command),
            Effect::Overlay(command) => self.overlay.execute(command),
            Effect::Games(command) => self.games.execute(command),
            Effect::Streamer(command) => self.streamer.execute(command),
            Effect::Speech(command) => self.speech.execute(command, self.context.output_volume),
            // A replaced or removed personal banner's pictures leave the image cache, memory
            // and disk, and through it the UI's image map. The URLs are never logged.
            // Off the runtime's threads: a forget removes files.
            Effect::ForgetMedia(urls) => {
                if let Some(images) = self.images.clone() {
                    tokio::task::spawn_blocking(move || forget_media(Some(&*images), &urls));
                }
            }
            // "Copy voice diagnostics" (#1226): `--debug-info`'s text, gathered off the
            // runtime's threads (`desktop_rt.rs`); never logged. The answer is the asking
            // account's, under its link's session.
            Effect::Settings(flaxative_core::settings::SettingsCommand::CollectDiagnostics) => {
                let Some(link) = self.link(from, links) else {
                    return;
                };
                let report = link.reporter();
                self.desktop.collect_diagnostics(move |text| {
                    let text =
                        text.map(flaxative_core::settings::diagnostics::DiagnosticsText::new);
                    report(CoreEvent::Api(ApiResult::DiagnosticsCollected(text)));
                });
            }
            // The machine's settings and the status API token: written by the one persist
            // worker, answered to the account they came through.
            Effect::Persist(op) => {
                if let Some(link) = self.link(from, links) {
                    link.persistence().send(op);
                }
            }
            effect => {
                match from {
                    Some(key) => {
                        tracing::debug!(account = %key, "an account's effect without its link; dropped")
                    }
                    None => tracing::debug!("an account's effect without an account; dropped"),
                }
                drop(effect);
            }
        }
    }

    /// After an event's effects: the shell, global shortcuts and the status API follow the
    /// client; the status API follows the call's account, not the front one (multi-instance
    /// spec §8). The overlay follows once per batch instead ([`Self::follow_overlay`]).
    pub(crate) fn follow(&mut self, client: &Client) {
        self.shell.follow(client.machine());
        self.shortcuts.follow(client.machine());
        self.publish_status(&client.view());
    }

    /// Once per batch of the store's loop, next to the publish: the overlay follows the call's
    /// account (multi-instance spec §8). Six voice states changing in one batch (one
    /// `VOICE_STATE_UPDATE` each) are one change for the presenter, so its "more than five"
    /// rule sees them together (Overlay spec §8.2, #1083).
    pub(crate) fn follow_overlay(&mut self, client: &Client) {
        let view = client.view();
        let call = view.call_app().map_or(&*client.shown().app, |(_, app)| app);
        self.overlay.follow(call);
    }

    /// The link an effect of `from` uses (see [`link_of`]).
    fn link<'a>(
        &self,
        from: Option<AccountKey>,
        links: &'a mut AccountLinks,
    ) -> Option<&'a mut AccountLink> {
        link_of(from, self.context.shown, links)
    }

    /// Brings the status API in line with the settings and gives it the voice status; it
    /// tells its clients only when the status changed.
    fn publish_status(&mut self, view: &flaxative_core::client::ClientView<'_>) {
        let Some(status) = &self.status else {
            return;
        };
        if let Some(settings) = &view.machine.settings {
            let wanted = &settings.status_api;
            let known = self.status_settings.as_ref();
            if known.is_none_or(|(_, token)| *token != wanted.token) {
                status.set_token(SecretString::from(wanted.token.clone()));
            }
            if known.is_none_or(|(enabled, _)| *enabled != wanted.enabled) {
                status.set_enabled(wanted.enabled);
            }
            if known
                .is_none_or(|(enabled, token)| *enabled != wanted.enabled || *token != wanted.token)
            {
                self.status_settings = Some((wanted.enabled, wanted.token.clone()));
            }
            let control = settings.shell.status_api_control;
            if self.status_control != Some(control) {
                status.set_control(control);
                self.status_control = Some(control);
            }
        }
        // While it listens, users with the default avatar get its URL there (#889).
        let default_avatars =
            status
                .local_addr()
                .zip(view.machine.settings.as_ref())
                .map(|(addr, settings)| {
                    selectors::voice_status::DefaultAvatarBase::new(
                        addr,
                        settings.status_api.token.clone(),
                    )
                });
        status.publish(selectors::voice_status::client_voice_status_with(
            view,
            default_avatars.as_ref(),
        ));
    }
}

impl EffectContext {
    fn of(client: &Client) -> Self {
        Self {
            shown: client.shown().key,
            // A device is shared in the call (multi-instance spec §8).
            share_target: device_share_target(call_app(client)),
            output_volume: client.machine().voice.settings.output_volume,
            window_focused: client.machine().ui.window_focused,
        }
    }
}

/// The store of the account in the call (its owner, else one on its way into voice), else
/// the shown one's: the call's camera and shares are that account's, not the front one's.
fn call_app(client: &Client) -> &App {
    client
        .voice_account()
        .and_then(|key| client.account(key))
        .map_or(&client.shown().app, |account| &account.app)
}

/// The lists capture devices are paired over: the camera's devices (without the system
/// default) and the audio engine's inputs, by id and name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PairingLists {
    videos: Vec<flaxative_capture::camera::CameraDevice>,
    inputs: Vec<(String, String)>,
}

impl PairingLists {
    fn of(machine: &flaxative_core::Machine) -> Self {
        Self {
            videos: machine
                .voice
                .camera_devices
                .iter()
                .filter(|device| !device.id.is_system_default() && !device.id.0.is_empty())
                .map(|device| flaxative_capture::camera::CameraDevice {
                    id: device.id.0.clone(),
                    name: device.name.clone(),
                })
                .collect(),
            inputs: machine
                .voice
                .devices
                .inputs
                .iter()
                .filter(|input| !input.id.is_system_default())
                .map(|input| (input.id.0.clone(), input.name.clone()))
                .collect(),
        }
    }
}

/// The box and rate a device share captures at with the settings as they are (Capture card
/// spec §4.1: the stream quality in the device context): what the picker's preview of a
/// device opens it at, so that going live keeps its capture.
fn device_share_target(app: &App) -> CaptureTarget {
    use flaxative_core::voice::stream::{
        ShareContext, effective_quality_in, entitlement, preset_size,
    };
    let (resolution, fps) = effective_quality_in(
        &app.machine.voice.settings.video,
        entitlement(app).higher_quality,
        ShareContext::Device,
    );
    let (max_width, max_height) = preset_size(resolution);
    CaptureTarget {
        max_width,
        max_height,
        fps,
    }
}

/// The link an effect of `from` uses: its own; a machine event's (`from` is `None`) uses the
/// shown account's. An account without a link gets none, never another account's: its
/// request, URL or answer must not go to another instance under another token.
fn link_of(
    from: Option<AccountKey>,
    shown: AccountKey,
    links: &mut AccountLinks,
) -> Option<&mut AccountLink> {
    let key = from.unwrap_or(shown);
    let link = links.get_mut(&key);
    if link.is_none() {
        tracing::debug!(account = %key, "no link for a machine effect; dropped");
    }
    link
}

/// `Effect::ForgetMedia` (personal name banners spec §8.4): each URL leaves `images` (the
/// platform cache: memory, disk, a load on its way); the UI's image map drops it at its next
/// snapshot (`Images::sync_forgotten`). Blocking: a forget removes files. Logs the count
/// only.
pub(crate) fn forget_media(images: Option<&dyn ImageLoader>, urls: &MediaUrls) {
    let Some(images) = images else {
        return;
    };
    tracing::debug!(?urls, "forgetting a replaced or removed banner's pictures");
    for url in &urls.0 {
        images.forget(url);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use flaxative_ui::images::{ImageError, ImageState, Images, LoadedImage, Message, Picture};
    use iced::futures::future::BoxFuture;
    use url::Url;

    use crate::account_link::TestParts;

    use super::*;

    /// An image cache in memory: what it holds, and what it forgot, numbered.
    #[derive(Default)]
    struct MemoryCache {
        held: Mutex<Vec<Url>>,
        forgotten: Mutex<Vec<Url>>,
    }

    impl ImageLoader for MemoryCache {
        fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
            Box::pin(async { Err(ImageError("not loaded here".to_owned())) })
        }

        fn forget(&self, url: &Url) {
            self.held.lock().expect("held").retain(|held| held != url);
            self.forgotten.lock().expect("forgotten").push(url.clone());
        }

        fn forgotten_since(&self, seen: u64) -> flaxative_ui::images::ForgottenSince {
            let forgotten = self.forgotten.lock().expect("forgotten");
            let start = usize::try_from(seen)
                .unwrap_or(usize::MAX)
                .min(forgotten.len());
            let last = u64::try_from(forgotten.len()).unwrap_or(u64::MAX);
            flaxative_ui::images::ForgottenSince {
                mark: last,
                urls: forgotten[start..].to_vec(),
                missed: false,
            }
        }
    }

    /// Review Focus 3: `Effect::ForgetMedia` reaches the platform's cache, and through it the
    /// UI's image map; another picture stays in both.
    #[test]
    fn runtime_forget_media_reaches_both_caches() {
        let cache = Arc::new(MemoryCache::default());
        let mut images = Images::new(cache.clone());
        let old = Url::parse("http://127.0.0.1:9/media/nameplates/1/5d41402a.webp?size=640")
            .expect("url");
        let other = Url::parse("http://127.0.0.1:9/media/nameplates/2/1f2e3d4c.webp?size=640")
            .expect("url");
        for url in [&old, &other] {
            let _ = images.request(url);
            images.update(Message::Loaded {
                load_id: images.loading_id(url).expect("load in flight"),
                url: url.clone(),
                result: Ok(Picture::Still(iced::widget::image::Handle::from_rgba(
                    1,
                    1,
                    vec![0, 0, 0, 255],
                ))),
            });
            assert_eq!(images.state(url), ImageState::Ready);
            cache.held.lock().expect("held").push(url.clone());
        }

        forget_media(Some(&*cache), &MediaUrls(vec![old.clone()]));
        assert_eq!(*cache.held.lock().expect("held"), vec![other.clone()]);
        // The UI's map follows at its next snapshot.
        assert_eq!(images.state(&old), ImageState::Ready);
        images.sync_forgotten();
        assert_eq!(images.state(&old), ImageState::Unknown);
        assert_eq!(images.state(&other), ImageState::Ready);
        // Without a cache (no window), nothing happens and nothing panics.
        forget_media(None, &MediaUrls(vec![other]));
    }

    fn key(n: u32) -> AccountKey {
        AccountKey::from_stored(n).expect("a key")
    }

    /// The review of plan Task 13: an effect of an account without a link is dropped; only a
    /// machine event's effect falls back to the shown account's link.
    #[tokio::test]
    async fn an_effect_of_an_account_without_a_link_never_takes_the_shown_ones() {
        let parts = TestParts::new();
        let instance = Url::parse("http://127.0.0.1:9/").expect("a URL");
        let mut links = AccountLinks::new();
        links.insert(AccountKey::FIRST, parts.link(AccountKey::FIRST, &instance));

        let shown = AccountKey::FIRST;
        assert!(link_of(Some(key(2)), shown, &mut links).is_none());
        let own = link_of(Some(AccountKey::FIRST), shown, &mut links).map(|link| link.key());
        assert_eq!(own, Some(AccountKey::FIRST));
        let machine = link_of(None, shown, &mut links).map(|link| link.key());
        assert_eq!(machine, Some(AccountKey::FIRST));

        links.insert(key(2), parts.link(key(2), &instance));
        let second = link_of(Some(key(2)), shown, &mut links).map(|link| link.key());
        assert_eq!(second, Some(key(2)));
    }
}
