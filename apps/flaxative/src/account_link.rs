//! [`AccountLink`]: what one account of the client is served by (multi-instance spec §5.3,
//! plan Task 13): its REST client, its gateway connection and their counters, the identity
//! check's token, the authenticator secret, the token swap after a password change, its
//! uploads, its media hosts and its way into local storage.
//!
//! The runtime keeps one link per account ([`AccountLinks`]), the one being added included. An
//! account's effect (`flaxative_core::effect_scope`) is executed by the link its key names
//! ([`AccountLink::execute`]); its answers come back with that key and the link's counters,
//! and an answer of an earlier session ([`AccountLink::on_api`]) or connection
//! ([`AccountLink::on_gateway`]) of the same link is dropped. Every link feeds the one
//! persist worker, in effect order (review of plan Task 10): its operations are answered to
//! its own key. Removing an account stops its link ([`AccountLink::stop`]).
//!
//! A link sends its token only to its own origins ([`AllowedOrigins`]: its instance and the
//! endpoints of its instance's discovery document, compared by origin), and its writes wait
//! only for its own (its write queues are its own: an instance that is slow to answer holds
//! up no other account). All links run at once: none waits for another to connect (plan
//! Task 18).
//!
//! Nothing here logs a token, a URL with a token or an account's name; logs name the account
//! by its key (`account = %key`).

use std::collections::BTreeMap;
use std::sync::Arc;

use flaxative_core::{
    AccountKey, ApiRequest, App, ClientEvent, CoreError, CoreEvent, Effect, EffectId, GatewayState,
    PersistOp, TimerId,
};
use fluxer_api::ApiClient;
use fluxer_gateway::{FrameDirection, FrameTap};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use url::Url;
use uuid::Uuid;

use crate::account_rt::{AccountRuntime, TokenSwap};
use crate::admin_rt::SudoTokens;
use crate::audio_rt::Media;
use crate::media_rt::Refresher;
use crate::origins::AllowedOrigins;
use crate::preview_rt::Previews;
use crate::record::Recorder;
use crate::runtime::{
    GatewayLink, GatewaySession, IoEvent, Job, PersistJob, Services, close_gateway, core_error,
    gateway_task, is_ordered_write, is_own_settings_write, is_own_user_write, perform,
};
use crate::upload_rt::{UploadReader, Uploads};

/// How often a request body's progress reaches the store (a personal name banner's upload,
/// #1546): often enough to move, rarely enough to cost nothing.
const PROGRESS_EVERY: std::time::Duration = std::time::Duration::from_millis(150);

/// Whether `req` is one of the identifier-first sign-in's requests (official fluxer #4950).
fn is_identifier_sign_in(req: &ApiRequest) -> bool {
    matches!(
        req,
        ApiRequest::Identify { .. }
            | ApiRequest::SendSignInCode { .. }
            | ApiRequest::VerifySignInCode { .. }
    )
}

/// What the log says of a failed request. A refusal of the identifier-first sign-in can repeat
/// the login or the code that was typed, so only its status is said.
fn logged_error(signs_in: bool, error: &CoreError) -> String {
    match error {
        CoreError::Http { status, .. } if signs_in => format!("HTTP {status}"),
        _ if signs_in => "a sign-in request was not answered as expected".to_owned(),
        _ => error.to_string(),
    }
}

/// Every account's link, by key.
pub(crate) type AccountLinks = BTreeMap<AccountKey, AccountLink>;

/// The event a timer started by `from`'s effect (`None`: the machine's) fires as: it comes
/// back to the account that started it, or to the machine.
pub(crate) fn timer_event(from: Option<AccountKey>, id: TimerId) -> ClientEvent {
    match from {
        Some(key) => ClientEvent::Account(key, CoreEvent::Timer(id)),
        None => ClientEvent::Machine(CoreEvent::Timer(id)),
    }
}

/// Starts the timer of `Effect::Schedule { id, after }` started by `from` (`None`: the
/// machine): it fires as [`timer_event`] on `io`.
pub(crate) fn schedule(
    io: &mpsc::UnboundedSender<IoEvent>,
    from: Option<AccountKey>,
    id: TimerId,
    after: std::time::Duration,
) {
    let io = io.clone();
    let fired = timer_event(from, id);
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        let _ = io.send(IoEvent::Client(fired));
    });
}

/// A link's way into local storage: the one persist worker, which answers every operation
/// sent through here to this link's account (review of plan Task 10: one worker that every
/// runtime feeds, in effect order).
#[derive(Clone)]
pub(crate) struct LinkPersistence {
    key: AccountKey,
    jobs: mpsc::UnboundedSender<PersistJob>,
}

impl LinkPersistence {
    pub(crate) fn new(key: AccountKey, jobs: mpsc::UnboundedSender<PersistJob>) -> Self {
        Self { key, jobs }
    }

    /// Queues `op`, answered to this link's account.
    pub(crate) fn send(&self, op: PersistOp) {
        if self.jobs.send(PersistJob::Op(self.key, op)).is_err() {
            tracing::warn!(account = %self.key, "local storage has stopped; a write was lost");
        }
    }

    /// Tells the worker the instance the link is on, so that a token it then saves before
    /// its user is recorded is filed under that instance (multi-instance plan, Task 15).
    fn session(&self, instance: &Url) {
        let _ = self
            .jobs
            .send(PersistJob::Session(self.key, instance.clone()));
    }

    /// Queues the token swap's keyring step; whether the worker still runs.
    fn replace_token(&self, token: SecretString, instance: &Url) -> bool {
        self.session(instance);
        self.jobs
            .send(PersistJob::ReplaceToken(self.key, token))
            .is_ok()
    }
}

/// What a link shares with the runtime: its queue of events, the machine's sound files and
/// previews it downloads into, the file reader of icons, the recorder.
#[derive(Clone)]
pub(crate) struct LinkShared {
    pub(crate) io: mpsc::UnboundedSender<IoEvent>,
    pub(crate) media: Media,
    pub(crate) previews: Previews,
    pub(crate) files: Arc<dyn UploadReader>,
    pub(crate) recorder: Option<Arc<Recorder>>,
    /// "Import Discord template"'s lookup (#1533).
    pub(crate) templates: Option<crate::template_rt::TemplateLookup>,
    /// The voice message runtime (sub-project 15): one per process, as there is one recorder
    /// app-wide; each command answers the account that sent it.
    pub(crate) voice_notes: crate::voice_note_rt::VoiceNotes,
}

/// A link's write queues, each running its requests one after the other in the order they
/// were made. Each account has its own: a write to one instance never waits for another's.
struct WriteQueues {
    /// Message writes ([`is_ordered_write`]).
    writes: mpsc::UnboundedSender<Job>,
    /// The writes of the signed-in user, one at a time ([`is_own_user_write`], #1169).
    user_writes: mpsc::UnboundedSender<Job>,
    /// The writes of the account's settings, one at a time ([`is_own_settings_write`],
    /// #1169).
    settings_writes: mpsc::UnboundedSender<Job>,
    tasks: [JoinHandle<()>; 3],
}

impl WriteQueues {
    /// Starts the three queues. Must be called inside a tokio runtime.
    fn start() -> Self {
        fn queue() -> (mpsc::UnboundedSender<Job>, JoinHandle<()>) {
            let (jobs, mut rx) = mpsc::unbounded_channel::<Job>();
            let task = tokio::spawn(async move {
                while let Some(job) = rx.recv().await {
                    job.await;
                }
            });
            (jobs, task)
        }
        let (writes, writes_task) = queue();
        let (user_writes, user_task) = queue();
        let (settings_writes, settings_task) = queue();
        Self {
            writes,
            user_writes,
            settings_writes,
            tasks: [writes_task, user_task, settings_task],
        }
    }

    /// Drops what is queued and stops the request each queue is running.
    fn stop(&self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// What the link knows of its account's store as the last event left it
/// ([`AccountLink::follow`]).
struct LinkSession {
    token: Option<SecretString>,
    instance: Url,
    installation_id: Uuid,
}

/// One account's runtime (spec §5.3).
pub(crate) struct AccountLink {
    key: AccountKey,
    /// The client for the account's instance; rebuilt when the instance changes.
    api: Option<ApiClient>,
    /// Counts the changes of the account's session token and of its instance. REST answers to
    /// requests made under another session are dropped: they belong to a login that is no
    /// longer (or not yet) the account's, or to an instance it left.
    epoch: u64,
    gateway: Option<GatewayLink>,
    /// Counts gateway connections; events of an earlier one are dropped.
    generation: u64,
    /// The identity check's token, in memory only (`admin_rt.rs`).
    sudo: SudoTokens,
    /// The prepared authenticator secret (`account_rt.rs`).
    account: AccountRuntime,
    /// The token swap after a password change (`account_rt.rs`, Settings spec §8.2).
    swap: TokenSwap,
    uploads: Uploads,
    /// The account's media hosts (its instance's media and static endpoints), as last
    /// followed.
    media_hosts: Vec<Url>,
    /// Where the account's token may go: its instance and its endpoints, as last followed.
    origins: AllowedOrigins,
    /// The instance and endpoints [`AccountLink::origins`] and
    /// [`AccountLink::media_hosts`] were made from: they are made again only when these
    /// change, not after every event.
    followed: Option<(Url, Option<fluxer_proto::Endpoints>)>,
    /// Its own write queues.
    queues: WriteQueues,
    persistence: LinkPersistence,
    session: LinkSession,
    shared: LinkShared,
    /// The gateway event the token swap held, handed on after the answer that freed it
    /// ([`AccountLink::take_held`]).
    held: Option<(u64, CoreEvent)>,
}

impl AccountLink {
    /// The link of account `key`, which is on `instance` and not signed in yet. Must be called
    /// inside a tokio runtime (its write queues start).
    pub(crate) fn new(
        key: AccountKey,
        instance: Url,
        sudo: SudoTokens,
        persistence: LinkPersistence,
        shared: LinkShared,
    ) -> Self {
        let uploads = Uploads::new(Arc::clone(&shared.files));
        Self {
            key,
            api: None,
            epoch: 0,
            gateway: None,
            generation: 0,
            sudo,
            account: AccountRuntime::default(),
            swap: TokenSwap::default(),
            uploads,
            media_hosts: Vec::new(),
            origins: AllowedOrigins::of_urls([&instance]),
            followed: None,
            queues: WriteQueues::start(),
            persistence,
            session: LinkSession {
                token: None,
                instance,
                installation_id: Uuid::nil(),
            },
            shared,
            held: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn key(&self) -> AccountKey {
        self.key
    }

    #[cfg(test)]
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Where the account's token may go, as last followed.
    #[cfg(test)]
    pub(crate) fn origins(&self) -> &AllowedOrigins {
        &self.origins
    }

    /// The origins of the account's media hosts.
    pub(crate) fn media_origins(&self) -> AllowedOrigins {
        AllowedOrigins::of_urls(&self.media_hosts)
    }

    pub(crate) fn persistence(&self) -> &LinkPersistence {
        &self.persistence
    }

    /// Takes the account's store as an event left it, before that event's effects run.
    /// `token_before` is the store's token before the event: when the token changed, or the
    /// signed-out account went to another instance, the session is another one, and its
    /// uploads, identity check token, authenticator secret and password change end with the
    /// one before. Returns whether the account's media hosts changed.
    pub(crate) fn follow(
        &mut self,
        app: &App,
        installation_id: Uuid,
        token_before: Option<&SecretString>,
    ) -> bool {
        let token = app.session.token();
        let moved = self.session.instance != app.session.instance;
        if moved || !same_token(token_before, token) {
            self.epoch += 1;
            // Uploads belong to the session they were started in, and so does the identity
            // check's token.
            self.uploads.cancel_all();
            self.sudo.end_session();
            self.account.end_session();
            self.swap.session_changed();
        }
        // Copied only when they changed: this runs for every link after every event.
        if !same_token(self.session.token.as_ref(), token) {
            self.session.token = token.cloned();
        }
        if moved {
            self.session.instance = app.session.instance.clone();
        }
        self.session.installation_id = installation_id;
        let followed = self.followed.as_ref().is_some_and(|(instance, endpoints)| {
            *instance == app.session.instance && *endpoints == app.session.endpoints
        });
        if followed {
            return false;
        }
        self.followed = Some((app.session.instance.clone(), app.session.endpoints.clone()));
        // The instance itself (where the login and the discovery go), and the endpoints its
        // discovery document named.
        let mut origins = app
            .session
            .endpoints
            .as_ref()
            .map(AllowedOrigins::of)
            .unwrap_or_default();
        origins.add(&app.session.instance);
        self.origins = origins;
        let hosts: Vec<Url> = app
            .session
            .endpoints
            .as_ref()
            .map(|endpoints| {
                [&endpoints.media, &endpoints.static_cdn]
                    .into_iter()
                    .filter_map(|endpoint| Url::parse(endpoint).ok())
                    .collect()
            })
            .unwrap_or_default();
        if hosts == self.media_hosts {
            return false;
        }
        self.media_hosts = hosts;
        true
    }

    /// After the event's effects: the token swap ends once the store's token is no longer
    /// the one it replaced.
    pub(crate) fn effects_done(&mut self) {
        self.swap.follow(self.session.token.as_ref());
    }

    /// Executes one of the account's effects (`flaxative_core::effect_scope` says
    /// `Scope::Account`). `token_before` is the account's session token before the event
    /// that produced `effect`: a logout drops the token in the store before its `Logout`
    /// request is executed.
    pub(crate) fn execute(&mut self, effect: Effect, token_before: Option<&SecretString>) {
        match effect {
            Effect::Api { id, req } => self.execute_api(id, req, token_before),
            Effect::ConnectGateway {
                url,
                token,
                e2ee_capable,
            } => {
                if !self.origins.allows(&url) {
                    // The token goes to its own instance only (spec §11); the connection
                    // never opens, as with a URL that cannot be reached.
                    tracing::warn!(account = %self.key, "the gateway is not on the account's own origins; not connecting");
                    let _ = self.shared.io.send(IoEvent::Client(ClientEvent::Account(
                        self.key,
                        CoreEvent::GatewayState(GatewayState::Disconnected),
                    )));
                    return;
                }
                self.swap.gateway = Some((url.clone(), e2ee_capable));
                let token = self.swap.token(token);
                self.connect_gateway(url, token, e2ee_capable);
            }
            Effect::DisconnectGateway => {
                self.swap.gateway = None;
                self.disconnect_gateway();
                // The connection no longer reports anything; say it for it.
                let _ = self.shared.io.send(IoEvent::Client(ClientEvent::Account(
                    self.key,
                    CoreEvent::GatewayState(GatewayState::Disconnected),
                )));
            }
            Effect::SendGateway(frame) => match &self.gateway {
                Some(link) => {
                    let _ = link.frames.send(frame);
                }
                None => {
                    tracing::debug!(account = %self.key, "dropping a gateway frame: not connected")
                }
            },
            Effect::Persist(op) => {
                // A token goes under the instance this link's session is on, never one a
                // record names (review of plan Task 14).
                if matches!(
                    op,
                    PersistOp::SaveToken(_) | PersistOp::ClearToken | PersistOp::RekeyToken { .. }
                ) {
                    self.persistence.session(&self.session.instance);
                }
                self.persistence.send(op);
            }
            Effect::Schedule { id, after } => schedule(&self.shared.io, Some(self.key), id, after),
            // No path, file content or URL of these is logged (see `upload_rt.rs`).
            // Voice messages: no path, file or channel of these is logged (`voice_note_rt.rs`).
            Effect::VoiceNote(command) => {
                let report = self.reporter();
                self.shared.voice_notes.execute(command, Arc::new(report));
            }
            Effect::Upload(command) => {
                let client = self.api_client(self.session.token.clone());
                let report: crate::upload_rt::Report = {
                    let report = self.reporter();
                    Arc::new(move |event| report(CoreEvent::Upload(event)))
                };
                self.uploads.execute(command, client, report);
            }
            // The authenticator secret and the sudo token (`account_rt.rs`); the command's
            // `Debug` would name the account, so it is not logged.
            Effect::Settings(command) => {
                if let Some(result) = self.account.execute(command, &self.sudo) {
                    self.reporter()(CoreEvent::Api(result));
                }
            }
            effect => {
                tracing::debug!(account = %self.key, effect = effect_name(&effect), "not an account's effect; dropped");
            }
        }
    }

    /// The answer `event` to a request made under session number `epoch`: `None` when that
    /// session is over. The success of a deletion is still handed on right after the sign-out
    /// that ended its session (the server revokes the token before it answers): the store
    /// knows whether it was asked for.
    pub(crate) fn on_api(&mut self, epoch: u64, event: CoreEvent) -> Option<CoreEvent> {
        let late_deletion = self.epoch.checked_sub(1) == Some(epoch)
            && self.session.token.is_none()
            && matches!(
                event,
                CoreEvent::Api(flaxative_core::ApiResult::AccountDeleted(_))
            );
        if epoch != self.epoch && !late_deletion {
            tracing::debug!(account = %self.key, "dropping the answer to an earlier session");
            return None;
        }
        if let CoreEvent::EffectFailed { id, .. } = &event {
            self.held = self.swap.failed(*id);
        }
        Some(event)
    }

    /// The gateway event the answer just handed on freed, if its connection is still the
    /// current one.
    pub(crate) fn take_held(&mut self) -> Option<CoreEvent> {
        self.held
            .take()
            .filter(|(generation, _)| *generation == self.generation)
            .map(|(_, held)| held)
    }

    /// `event` from gateway connection number `generation`: `None` when that connection is
    /// over, or when the token swap holds it.
    pub(crate) fn on_gateway(&mut self, generation: u64, event: CoreEvent) -> Option<CoreEvent> {
        if generation != self.generation {
            tracing::debug!(account = %self.key, "dropping an event of an earlier gateway connection");
            return None;
        }
        (!self.swap.hold(generation, &event)).then_some(event)
    }

    /// The new session token of a password change made under session number `epoch`.
    pub(crate) fn on_new_token(&mut self, epoch: u64, token: SecretString) {
        if epoch == self.epoch {
            self.replace_token(token);
        } else {
            tracing::debug!(account = %self.key, "dropping the token of an earlier session");
        }
    }

    /// Stops the link: its gateway session is closed (the returned task ends when it is),
    /// its uploads and queued writes stop and its identity check's token is forgotten.
    pub(crate) fn stop(mut self) -> Option<JoinHandle<()>> {
        self.uploads.cancel_all();
        self.queues.stop();
        self.sudo.end_session();
        self.account.end_session();
        self.generation += 1;
        self.gateway
            .take()
            .map(|link| tokio::spawn(close_gateway(link)))
    }

    /// Sends `event` back to this account as an answer of the current session.
    pub(crate) fn reporter(&self) -> impl Fn(CoreEvent) + Send + Sync + 'static {
        let io = self.shared.io.clone();
        let key = self.key;
        let epoch = self.epoch;
        move |event| {
            let _ = io.send(IoEvent::Api { key, epoch, event });
        }
    }

    /// The REST client for the account's instance, signed in with `token`.
    pub(crate) fn api_client(&mut self, token: Option<SecretString>) -> ApiClient {
        let instance = &self.session.instance;
        let base = match &self.api {
            Some(api) if api.instance() == instance => api.clone(),
            _ => {
                let mut api = ApiClient::new(instance.clone(), self.session.installation_id);
                if let Some(recorder) = &self.shared.recorder {
                    let recorder = Arc::clone(recorder);
                    api = api.with_observer(Arc::new(move |exchange| {
                        recorder.rest_exchange(
                            exchange.method,
                            exchange.url,
                            exchange.request_body,
                            exchange.status,
                            exchange.response_body,
                        );
                    }));
                }
                self.api = Some(api.clone());
                api
            }
        };
        // The token goes to the account's own instance only (spec §11). No origin check here:
        // `base` is built on `self.session.instance`, which `follow` always puts in
        // `self.origins`, so such a check could never refuse (review F10 of #1403). What
        // keeps the token on the instance is `ApiClient` itself: it builds every URL it
        // sends the token with on its instance, follows a redirect only to the request's
        // own origin (#1400), and its requests to other origins (media, presigned uploads)
        // carry no token.
        // After a password change the store still holds the old token (spec §8.2).
        match token.map(|token| self.swap.token(token)) {
            Some(token) => base.with_token(token),
            None => base,
        }
    }

    /// Re-signs an expired attachment URL of this account with
    /// `POST /attachments/refresh-urls`, waiting for the answer on the calling (blocking
    /// pool) thread.
    pub(crate) fn url_refresher(&mut self) -> Refresher {
        let client = self.api_client(self.session.token.clone());
        let handle = tokio::runtime::Handle::current();
        Arc::new(move |url: &Url| {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            let client = client.clone();
            let url = url.clone();
            handle.spawn(async move {
                let _ = tx.send(client.refresh_attachment_urls(&[url]).await);
            });
            match rx.recv() {
                Ok(Ok(refreshed)) => refreshed
                    .into_iter()
                    .next()
                    .and_then(|refreshed| Url::parse(&refreshed.refreshed).ok()),
                Ok(Err(error)) => {
                    tracing::debug!(%error, "the video's URL could not be refreshed");
                    None
                }
                Err(_) => None,
            }
        })
    }

    /// The token request `req` goes with: none before there is a session, the request's own
    /// for a session the client discards, else the account's (`token_before` when the event
    /// dropped it: a logout).
    fn request_token(
        &self,
        req: &ApiRequest,
        token_before: Option<&SecretString>,
    ) -> Option<SecretString> {
        match req {
            // A session the client discards: it goes with its own token (#1366).
            ApiRequest::RevokeLogin { token, .. } => Some(token.clone()),
            // Sent before there is a session; a token left over from one must not go along.
            ApiRequest::Login { .. }
            | ApiRequest::LoginTotp { .. }
            | ApiRequest::StartBrowserSignIn { .. }
            | ApiRequest::PollBrowserSignIn { .. }
            | ApiRequest::CancelBrowserSignIn { .. }
            | ApiRequest::Identify { .. }
            | ApiRequest::SendSignInCode { .. }
            | ApiRequest::VerifySignInCode { .. }
            | ApiRequest::Register(_)
            | ApiRequest::RecoverAccount(_)
            | ApiRequest::CheckResetToken(_)
            | ApiRequest::ForgotPassword(_)
            | ApiRequest::UsernameSuggestions { .. }
            | ApiRequest::UsernameAvailability { .. }
            | ApiRequest::ConfirmWebApp { .. }
            | ApiRequest::FetchStatusPage { .. }
            | ApiRequest::ResetPassword { .. } => None,
            _ => self.session.token.as_ref().or(token_before).cloned(),
        }
    }

    fn execute_api(&mut self, id: EffectId, req: ApiRequest, token_before: Option<&SecretString>) {
        if flaxative_core::is_no_instance(&self.session.instance) {
            // No instance is named yet (#1556): nothing is sent anywhere. The store sends no
            // request then; this is the second lock.
            tracing::warn!(account = %self.key, "a request without an instance; not sent");
            let event = CoreEvent::EffectFailed {
                id,
                error: CoreError::Network("no instance is named".to_owned()),
            };
            let _ = self.shared.io.send(IoEvent::Api {
                key: self.key,
                epoch: self.epoch,
                event,
            });
            return;
        }
        // The reducer bound the identifier to the selected instance, and a discarded session's
        // token to the one that issued it. Check the followed link before even constructing
        // its API client; a delayed effect may not retarget.
        let on_target = match &req {
            ApiRequest::Identify {
                expected_instance, ..
            } => flaxative_core::identify::matches_target(
                expected_instance,
                &self.session.instance,
            ),
            ApiRequest::RevokeLogin { instance, .. } => *instance == self.session.instance,
            _ => true,
        };
        if !on_target {
            tracing::debug!(account = %self.key, "sign-in target changed; not sent");
            let event = CoreEvent::EffectFailed {
                id,
                error: CoreError::Network("sign-in target changed".to_owned()),
            };
            let _ = self.shared.io.send(IoEvent::Api {
                key: self.key,
                epoch: self.epoch,
                event,
            });
            return;
        }
        let token = self.request_token(&req, token_before);
        let client = self.api_client(token);
        if matches!(req, ApiRequest::ChangePassword { .. }) {
            self.swap.sent(id);
        }
        let ordered = is_ordered_write(&req);
        let own_user = is_own_user_write(&req);
        let own_settings = is_own_settings_write(&req);
        let io = self.shared.io.clone();
        let key = self.key;
        let epoch = self.epoch;
        let media = self.shared.media.clone();
        let previews = self.shared.previews.clone();
        let files = Arc::clone(&self.shared.files);
        let templates = self.shared.templates.clone();
        let sudo = self.sudo.scope(Some({
            let io = io.clone();
            Arc::new(move |event| {
                let _ = io.send(IoEvent::Api { key, epoch, event });
            })
        }));
        let account = self.account.scope(Some({
            let io = io.clone();
            Arc::new(move |token| {
                let _ = io.send(IoEvent::NewToken { key, epoch, token });
            })
        }));
        // A request body's progress, at most every `PROGRESS_EVERY` and always its end (#1546).
        let progress: fluxer_api::Progress = {
            let io = io.clone();
            let last = std::sync::Mutex::new(None::<std::time::Instant>);
            Arc::new(move |sent, total| {
                {
                    let Ok(mut last) = last.lock() else {
                        return;
                    };
                    let due = last.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY);
                    if !due && sent < total {
                        return;
                    }
                    *last = Some(std::time::Instant::now());
                }
                let event = CoreEvent::RequestProgress { id, sent, total };
                let _ = io.send(IoEvent::Api { key, epoch, event });
            })
        };
        let profile_queued = matches!(
            &req,
            ApiRequest::FetchProfile { .. } | ApiRequest::FetchCachedProfile { .. }
        )
        .then(std::time::Instant::now);
        let job = async move {
            let profile_started =
                profile_queued.map(|queued| (queued.elapsed(), std::time::Instant::now()));
            let services = Services {
                templates: templates.as_ref(),
                media: &media,
                previews: &previews,
                files: files.as_ref(),
                sudo: &sudo,
                account: &account,
                progress,
            };
            let personal = req.needs_personal_nameplates();
            let signs_in = is_identifier_sign_in(&req);
            let result = perform(&client, &services, id, req).await;
            if let Some((queued, started)) = profile_started {
                tracing::debug!(?queued, request = ?started.elapsed(), ok = result.is_ok(),
                    "profile fetch including retries");
            }
            let event = match result {
                Ok(result) => CoreEvent::Api(result),
                Err(error) => {
                    // The store's error is logged, not the transport's: a personal name banner
                    // answer that did not decode is a fixed text there (#1522 item 4).
                    let error = if personal {
                        crate::runtime::personal_core_error(error)
                    } else {
                        core_error(error)
                    };
                    tracing::debug!(error = %logged_error(signs_in, &error), "request failed");
                    CoreEvent::EffectFailed { id, error }
                }
            };
            let _ = io.send(IoEvent::Api { key, epoch, event });
        };
        if ordered {
            if self.queues.writes.send(Box::pin(job)).is_err() {
                tracing::warn!(account = %self.key, "the write queue has stopped; a request was lost");
            }
        } else if own_user {
            if self.queues.user_writes.send(Box::pin(job)).is_err() {
                tracing::warn!(account = %self.key, "the user write queue has stopped; a request was lost");
            }
        } else if own_settings {
            if self.queues.settings_writes.send(Box::pin(job)).is_err() {
                tracing::warn!(account = %self.key, "the settings write queue has stopped; a request was lost");
            }
        } else {
            tokio::spawn(job);
        }
    }

    /// A password change answered `token` (spec §8.2): the API client uses it from now on
    /// (1), the keyring gets it (2), and once that is done the gateway identifies with it
    /// (3, [`AccountLink::token_stored`]). The old connection, which the server cut, is ended
    /// at once so that it never tries the old token again. The store keeps the old token: the
    /// new one never reaches it.
    fn replace_token(&mut self, token: SecretString) {
        let Some(old) = self.session.token.clone() else {
            tracing::debug!(account = %self.key, "signed out before the password change's answer; token dropped");
            return;
        };
        self.swap.begin(old, token.clone());
        tracing::info!(account = %self.key, "password changed: the API client uses the new session token");
        // The identity check's token belonged to the session that ended.
        self.sudo.end_session();
        if self.gateway.is_some() {
            self.disconnect_gateway();
        }
        if !self
            .persistence
            .replace_token(token, &self.session.instance)
        {
            self.token_stored(false);
        }
    }

    /// The keyring step of the swap is done (`stored`) or failed; the gateway identifies
    /// with the new token either way: the user stays signed in.
    pub(crate) fn token_stored(&mut self, stored: bool) {
        if stored {
            tracing::info!(account = %self.key, "password changed: the new session token is stored");
        } else {
            tracing::warn!(
                account = %self.key,
                "password changed, but the new session token could not be stored in the \
                 keyring: this session goes on, the next start asks to log in again"
            );
        }
        let (Some(token), Some((url, e2ee_capable))) = (
            self.swap.current(self.session.token.as_ref()),
            self.swap.gateway.clone(),
        ) else {
            return;
        };
        tracing::info!(account = %self.key, "password changed: the gateway identifies with the new session token");
        self.connect_gateway(url, token, e2ee_capable);
    }

    fn connect_gateway(&mut self, url: Url, token: SecretString, e2ee_capable: bool) {
        self.disconnect_gateway();
        let (frames, frames_rx) = mpsc::unbounded_channel();
        let (stop, stop_rx) = oneshot::channel();
        let tap = self.shared.recorder.as_ref().map(|recorder| {
            let recorder = Arc::clone(recorder);
            let tap: FrameTap = Arc::new(move |direction, frame| {
                recorder.gateway_frame(direction == FrameDirection::Sent, frame);
            });
            tap
        });
        let task = tokio::spawn(gateway_task(GatewaySession {
            key: self.key,
            url,
            token,
            e2ee_capable,
            generation: self.generation,
            io: self.shared.io.clone(),
            frames: frames_rx,
            stop: stop_rx,
            tap,
        }));
        self.gateway = Some(GatewayLink { frames, stop, task });
    }

    /// Ends the current connection, if any; its remaining events are dropped from here on.
    fn disconnect_gateway(&mut self) {
        self.generation += 1;
        if let Some(link) = self.gateway.take() {
            // The task closes the session with a normal close code on its own time.
            tokio::spawn(close_gateway(link));
        }
    }
}

pub(crate) fn same_token(a: Option<&SecretString>, b: Option<&SecretString>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.expose_secret() == b.expose_secret(),
        (None, None) => true,
        _ => false,
    }
}

/// The effect's kind, for logs: effects hold tokens, URLs and message text.
fn effect_name(effect: &Effect) -> &'static str {
    match effect {
        Effect::Api { .. } => "Api",
        Effect::ConnectGateway { .. } => "ConnectGateway",
        Effect::DisconnectGateway => "DisconnectGateway",
        Effect::SendGateway(_) => "SendGateway",
        Effect::Persist(_) => "Persist",
        Effect::Notify(_) => "Notify",
        Effect::Schedule { .. } => "Schedule",
        Effect::OpenUrl(_) => "OpenUrl",
        Effect::Voice(_) => "Voice",
        Effect::Audio(_) => "Audio",
        Effect::Capture(_) => "Capture",
        Effect::Camera(_) => "Camera",
        Effect::Upload(_) => "Upload",
        Effect::Clipboard(_) => "Clipboard",
        Effect::OpenFileDialog(_) => "OpenFileDialog",
        Effect::Media(_) => "Media",
        Effect::Update(_) => "Update",
        Effect::Window(_) => "Window",
        Effect::Shell(_) => "Shell",
        Effect::Overlay(_) => "Overlay",
        Effect::Games(_) => "Games",
        Effect::Streamer(_) => "Streamer",
        Effect::Settings(_) => "Settings",
        Effect::ForgetMedia(_) => "ForgetMedia",
        Effect::Speech(_) => "Speech",
        Effect::VoiceNote(_) => "VoiceNote",
    }
}

/// The parts every test link is built from: a link's queues, ends held by the test.
#[cfg(test)]
pub(crate) struct TestParts {
    pub(crate) io_rx: mpsc::UnboundedReceiver<IoEvent>,
    pub(crate) persist_rx: mpsc::UnboundedReceiver<PersistJob>,
    pub(crate) shared: LinkShared,
    pub(crate) persist_tx: mpsc::UnboundedSender<PersistJob>,
    /// Keeps the sound files' engine alive.
    _voice: crate::voice_rt::VoiceRuntime,
}

#[cfg(test)]
impl TestParts {
    pub(crate) fn new() -> Self {
        let (io, io_rx) = mpsc::unbounded_channel();
        let (persist_tx, persist_rx) = mpsc::unbounded_channel();
        let (room, _room) = flaxative_voice::FakeRoom::new();
        let (host, control) = flaxative_audio::NullHost::new();
        let sink: crate::audio_rt::Sink = Arc::new(|_| {});
        let voice = crate::voice_rt::VoiceRuntime::start(
            crate::voice_rt::VoiceBackend::paced_null(room, host, control),
            sink,
            flaxative_video::FrameBus::new(),
            None,
        );
        let shared = LinkShared {
            io,
            media: voice.media().clone(),
            previews: Previews::new(flaxative_video::FrameBus::new()),
            files: Arc::new(crate::upload_rt::FileReader::new(
                crate::upload_rt::PastedImages::default(),
            )),
            recorder: None,
            templates: None,
            voice_notes: crate::voice_note_rt::VoiceNotes::new(
                Arc::clone(voice.audio_engine()),
                &std::env::temp_dir().join(format!("fluxer-link-test-{}", std::process::id())),
            ),
        };
        Self {
            io_rx,
            persist_rx,
            shared,
            persist_tx,
            _voice: voice,
        }
    }

    /// The link of `key` on `instance`, with its own identity check tokens.
    pub(crate) fn link(&self, key: AccountKey, instance: &Url) -> AccountLink {
        AccountLink::new(
            key,
            instance.clone(),
            SudoTokens::new(),
            LinkPersistence::new(key, self.persist_tx.clone()),
            self.shared.clone(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use flaxative_core::chat::{FileRef, FileSource, UploadCommand, UploadJobSpec, UploadPath};
    use flaxative_core::{ApiResult, CoreConfig, PersistResult};
    use fluxer_api::SudoToken;
    use fluxer_proto::{SendMessageRequest, Snowflake};

    use super::*;

    fn instance() -> Url {
        // Nothing listens there: every request fails at once, without leaving the machine.
        Url::parse("http://127.0.0.1:9/").expect("a URL")
    }

    fn key(n: u32) -> AccountKey {
        AccountKey::from_stored(n).expect("a key")
    }

    /// A store of `instance()` signed in with `token` (`None`: signed out).
    fn app(token: Option<&str>) -> App {
        app_on(&instance(), token)
    }

    /// A store of `instance` signed in with `token` (`None`: signed out). Its settings name
    /// `instance` too: the default ones would move it to the default instance.
    fn app_on(instance: &Url, token: Option<&str>) -> App {
        let mut app = App::new(CoreConfig::new(instance.clone()));
        if let Some(token) = token {
            let mut settings = flaxative_core::LocalSettings::new(Uuid::nil(), String::new());
            settings.instance_url = instance.clone();
            app.apply(CoreEvent::Persisted(PersistResult::Loaded {
                token: Some(SecretString::from(token.to_owned())),
                settings,
                cached_ready: None,
            }));
        }
        assert_eq!(
            app.session.instance, *instance,
            "the test store stays on the local test instance"
        );
        app
    }

    fn signed_in(link: &mut AccountLink, token: &str) {
        let app = app(Some(token));
        assert!(app.session.token().is_some(), "the test store is signed in");
        link.follow(&app, Uuid::nil(), None);
    }

    fn signed_out(link: &mut AccountLink, token_before: &str) {
        let before = SecretString::from(token_before.to_owned());
        link.follow(&app(None), Uuid::nil(), Some(&before));
    }

    fn api_event() -> CoreEvent {
        CoreEvent::Api(ApiResult::DiagnosticsCollected(None))
    }

    #[tokio::test]
    async fn answer_of_an_earlier_epoch_of_the_same_link_is_dropped() {
        let parts = TestParts::new();
        let mut link = parts.link(AccountKey::FIRST, &instance());
        signed_in(&mut link, "first-session");
        let first = link.epoch();
        assert!(link.on_api(first, api_event()).is_some());

        // A logout, then another login: two sessions later.
        signed_out(&mut link, "first-session");
        signed_in(&mut link, "second-session");
        let second = link.epoch();
        assert_eq!(second, first + 2);
        assert!(link.on_api(first, api_event()).is_none());
        assert!(link.on_api(second - 1, api_event()).is_none());
        assert!(link.on_api(second, api_event()).is_some());
        // The same store again is the same session.
        let app = app(Some("second-session"));
        let before = SecretString::from("second-session".to_owned());
        link.follow(&app, Uuid::nil(), Some(&before));
        assert_eq!(link.epoch(), second);

        // Another link's counter is its own.
        let other = parts.link(key(2), &instance());
        assert_eq!(other.epoch(), 0);
        assert_ne!(other.epoch(), link.epoch());
    }

    #[tokio::test]
    async fn deletion_success_survives_only_the_immediately_preceding_sign_out() {
        let deleted = || CoreEvent::Api(ApiResult::AccountDeleted(Default::default()));
        let parts = TestParts::new();
        let mut link = parts.link(AccountKey::FIRST, &instance());
        signed_in(&mut link, "first-session");
        let first = link.epoch();
        assert!(link.on_api(first, deleted()).is_some());

        // Signed out before the answer: only the deletion's success goes on.
        signed_out(&mut link, "first-session");
        assert!(link.on_api(first, deleted()).is_some());
        assert!(link.on_api(first, api_event()).is_none());
        let refusal = CoreEvent::EffectFailed {
            id: EffectId(1),
            error: flaxative_core::CoreError::Unauthorized,
        };
        assert!(link.on_api(first, refusal).is_none());

        // Signed in again: it is an earlier session's.
        signed_in(&mut link, "second-session");
        assert!(link.on_api(first, deleted()).is_none());
        // Signed out of that one: still not the session that just ended.
        signed_out(&mut link, "second-session");
        assert!(link.on_api(first, deleted()).is_none());
    }

    #[tokio::test]
    async fn deletion_success_does_not_follow_the_link_to_another_instance() {
        let parts = TestParts::new();
        let mut link = parts.link(AccountKey::FIRST, &instance());
        signed_in(&mut link, "first-session");
        let first = link.epoch();
        signed_out(&mut link, "first-session");
        let elsewhere = Url::parse("http://localhost:9/").expect("a URL");
        link.follow(&app_on(&elsewhere, None), Uuid::nil(), None);
        let deleted = CoreEvent::Api(ApiResult::AccountDeleted(Default::default()));
        assert!(link.on_api(first, deleted).is_none());
    }

    #[tokio::test]
    async fn api_effect_runs_on_its_accounts_link() {
        let mut parts = TestParts::new();
        let mut first = parts.link(AccountKey::FIRST, &instance());
        let mut second = parts.link(key(2), &instance());
        signed_in(&mut first, "first-token");
        signed_in(&mut second, "second-token");
        signed_out(&mut second, "second-token");
        signed_in(&mut second, "second-token-again");
        assert_ne!(first.epoch(), second.epoch());

        second.execute(
            Effect::Api {
                id: EffectId(41),
                req: ApiRequest::Discover,
            },
            None,
        );
        let answer = tokio::time::timeout(Duration::from_secs(30), parts.io_rx.recv())
            .await
            .expect("the request is answered")
            .expect("the queue is open");
        let IoEvent::Api {
            key: to,
            epoch,
            event,
        } = answer
        else {
            panic!("a REST answer");
        };
        assert_eq!(to, second.key());
        assert_eq!(epoch, second.epoch());
        assert!(
            matches!(
                event,
                CoreEvent::EffectFailed {
                    id: EffectId(41),
                    ..
                }
            ),
            "{event:?}"
        );
        // Only the second link's session takes it.
        assert!(first.on_api(epoch, event.clone()).is_none());
        assert!(second.on_api(epoch, event).is_some());

        // Its storage writes are answered to it too.
        second.execute(Effect::Persist(PersistOp::ClearToken), None);
        // A token operation is preceded by the instance the link is on (plan Task 15).
        assert!(matches!(
            parts.persist_rx.try_recv(),
            Ok(PersistJob::Session(to, _)) if to == key(2)
        ));
        assert!(matches!(
            parts.persist_rx.try_recv(),
            Ok(PersistJob::Op(to, PersistOp::ClearToken)) if to == key(2)
        ));
        // And its timers.
        second.execute(
            Effect::Schedule {
                id: TimerId(5),
                after: Duration::ZERO,
            },
            None,
        );
        let fired = tokio::time::timeout(Duration::from_secs(30), parts.io_rx.recv())
            .await
            .expect("the timer fires")
            .expect("the queue is open");
        assert!(matches!(
            fired,
            IoEvent::Client(ClientEvent::Account(to, CoreEvent::Timer(TimerId(5)))) if to == key(2)
        ));
    }

    /// #1366: the session of a login the client discards is ended with that login's token,
    /// never the account's own; a logout goes with the account's token.
    #[tokio::test]
    async fn a_discarded_login_is_revoked_with_its_own_token() {
        let parts = TestParts::new();
        let mut link = parts.link(key(2), &instance());
        signed_in(&mut link, "own-session");
        let revoke = ApiRequest::RevokeLogin {
            instance: instance(),
            token: SecretString::from("discarded-session".to_owned()),
        };
        let token = link.request_token(&revoke, None).expect("a token");
        assert_eq!(token.expose_secret(), "discarded-session");
        let token = link
            .request_token(&ApiRequest::Logout, None)
            .expect("a token");
        assert_eq!(token.expose_secret(), "own-session");
        // Signed out, the link has no token of its own: the request still carries one.
        let parts = TestParts::new();
        let link = parts.link(key(3), &instance());
        let token = link.request_token(&revoke, None).expect("a token");
        assert_eq!(token.expose_secret(), "discarded-session");
        assert!(link.request_token(&ApiRequest::Logout, None).is_none());
    }

    /// A public status summary never inherits the signed-in account's credential.
    #[tokio::test]
    async fn a_status_page_request_has_no_account_token() {
        let parts = TestParts::new();
        let mut link = parts.link(key(2), &instance());
        signed_in(&mut link, "private-session-token");
        let page = fluxer_proto::models::StatusPage {
            url: Url::parse("https://status.example.org/").expect("status URL"),
            format: Some(fluxer_proto::models::StatusPageFormat::Fluxer),
        };
        assert!(link
            .request_token(&ApiRequest::FetchStatusPage { page }, None)
            .is_none());
    }

    /// The review of plan Task 12: a timer without a key is the machine's, one with a key its
    /// account's; swapping the two arms of `timer_event` fails here.
    #[tokio::test]
    async fn a_timer_comes_back_to_the_machine_or_the_account_it_names() {
        let (io, mut io_rx) = mpsc::unbounded_channel();
        schedule(&io, None, TimerId(1), Duration::ZERO);
        let fired = io_rx.recv().await.expect("the machine's timer");
        assert!(matches!(
            fired,
            IoEvent::Client(ClientEvent::Machine(CoreEvent::Timer(TimerId(1))))
        ));
        schedule(&io, Some(key(2)), TimerId(2), Duration::ZERO);
        let fired = io_rx.recv().await.expect("the account's timer");
        assert!(matches!(
            fired,
            IoEvent::Client(ClientEvent::Account(to, CoreEvent::Timer(TimerId(2)))) if to == key(2)
        ));
    }

    /// A message with one small text file.
    fn upload(nonce: &str) -> Effect {
        Effect::Upload(UploadCommand::Start(UploadJobSpec {
            nonce: nonce.to_owned(),
            channel_id: Snowflake(1),
            request: SendMessageRequest::default(),
            files: vec![FileRef {
                id: 1,
                source: FileSource::Text("x".to_owned()),
                name: "message.txt".to_owned(),
                size: 1,
                content_type: "text/plain".to_owned(),
            }],
            mode: UploadPath::Multipart,
        }))
    }

    /// An instance that takes connections and never answers. Each accepted connection is
    /// handed to the test.
    async fn silent_instance() -> (Url, mpsc::UnboundedReceiver<tokio::net::TcpStream>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a local port");
        let instance = Url::parse(&format!(
            "http://{}/",
            listener.local_addr().expect("its address")
        ))
        .expect("a URL");
        let (accepted, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if accepted.send(stream).is_err() {
                    break;
                }
            }
        });
        (instance, rx)
    }

    /// Whether the peer of `stream` closed it within a second (reading anything else, or
    /// nothing in that time, says it is still open).
    async fn closed_by_peer(stream: &mut tokio::net::TcpStream) -> bool {
        use tokio::io::AsyncReadExt;
        let mut buffer = vec![0; 64 * 1024];
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        loop {
            match tokio::time::timeout_at(deadline, stream.read(&mut buffer)).await {
                // The request itself: keep reading.
                Ok(Ok(read)) if read > 0 => {}
                Ok(Ok(_) | Err(_)) => return true,
                Err(_) => return false,
            }
        }
    }

    /// The review of plan Task 13: the uploads really run (each has reached its instance and
    /// waits for the answer) when one account signs out.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn logout_stops_only_the_links_uploads_and_sudo() {
        let parts = TestParts::new();
        let (first_instance, mut first_server) = silent_instance().await;
        let (second_instance, mut second_server) = silent_instance().await;
        let mut first = parts.link(AccountKey::FIRST, &first_instance);
        let mut second = parts.link(key(2), &second_instance);
        let mut connections = Vec::new();
        for (link, instance, server, token) in [
            (
                &mut first,
                &first_instance,
                &mut first_server,
                "first-token",
            ),
            (
                &mut second,
                &second_instance,
                &mut second_server,
                "second-token",
            ),
        ] {
            link.follow(&app_on(instance, Some(token)), Uuid::nil(), None);
            link.sudo.scope(None).received(Some(SudoToken::new("sudo")));
            assert!(link.sudo.holds());
            link.execute(upload("nonce"), None);
            assert_eq!(link.uploads.running(), 1);
            let connection = tokio::time::timeout(Duration::from_secs(30), server.recv())
                .await
                .expect("the upload reaches its instance")
                .expect("the server runs");
            connections.push(connection);
        }
        let [mut first_upload, mut second_upload] =
            <[tokio::net::TcpStream; 2]>::try_from(connections).expect("two uploads");

        let before = SecretString::from("first-token".to_owned());
        first.follow(&app_on(&first_instance, None), Uuid::nil(), Some(&before));
        assert!(!first.sudo.holds());
        assert_eq!(first.uploads.running(), 0);
        assert!(
            closed_by_peer(&mut first_upload).await,
            "the signed-out account's upload is stopped"
        );
        // The other account's session goes on, its upload still waiting for the answer.
        assert!(second.sudo.holds());
        assert_eq!(second.uploads.running(), 1);
        assert!(!closed_by_peer(&mut second_upload).await);

        // Stopping a link ends its own only, too.
        assert!(first.stop().is_none(), "no gateway to close");
        assert!(!closed_by_peer(&mut second_upload).await);
        assert!(second.stop().is_none());
        assert!(closed_by_peer(&mut second_upload).await);
    }

    /// The three identifier-first requests of `account`'s sign-in, told apart by their tickets.
    fn identifier_first_requests(account: &str, expected_instance: &Url) -> [ApiRequest; 3] {
        let ticket = |name: &str| SecretString::from(format!("{account}-{name}-ticket"));
        [
            ApiRequest::Identify {
                serial: 1,
                expected_instance: expected_instance.clone(),
                request: fluxer_proto::IdentifyRequest {
                    email: Some(format!("{account}@example.com")),
                    login: None,
                },
            },
            ApiRequest::SendSignInCode {
                serial: 2,
                ticket: ticket("send"),
            },
            ApiRequest::VerifySignInCode {
                serial: 3,
                ticket: ticket("verify"),
                code: SecretString::from("123456".to_owned()),
                consent: None,
                global_name: None,
            },
        ]
    }

    /// The next request that reaches a [`silent_instance`], read until `end` was sent.
    async fn next_request(
        server: &mut mpsc::UnboundedReceiver<tokio::net::TcpStream>,
        end: &str,
    ) -> String {
        use tokio::io::AsyncReadExt;
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut stream = server.recv().await.expect("the server runs");
            let mut text = String::new();
            let mut buffer = vec![0; 4096];
            while !text.contains(end) {
                let read = stream.read(&mut buffer).await.expect("the request");
                assert!(read > 0, "the request ended before {end}: {text}");
                text.push_str(&String::from_utf8_lossy(&buffer[..read]));
            }
            text
        })
        .await
        .expect("the request reaches its instance")
    }

    /// Identifier-first sign-in (official fluxer #4950): each request goes to its own account's
    /// instance, and a session token, held or just dropped, never goes along.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn identifier_first_requests_go_to_their_own_instance_without_a_token() {
        let parts = TestParts::new();
        let before = SecretString::from("dropped-session".to_owned());
        let (first_instance, mut first_server) = silent_instance().await;
        let (second_instance, mut second_server) = silent_instance().await;
        let mut first = parts.link(AccountKey::FIRST, &first_instance);
        let mut second = parts.link(key(2), &second_instance);
        // One link still holds a token, the other just dropped one.
        first.follow(
            &app_on(&first_instance, Some("held-session")),
            Uuid::nil(),
            None,
        );
        second.follow(&app_on(&second_instance, None), Uuid::nil(), Some(&before));
        for (account, link, server) in [
            ("ada", &mut first, &mut first_server),
            ("bob", &mut second, &mut second_server),
        ] {
            let routes = [
                ("/auth/identify", "@example.com"),
                ("/auth/email-code/send", "-send-ticket"),
                ("/auth/email-code/verify", "123456"),
            ];
            let expected_instance = link.session.instance.clone();
            for (request, (route, end)) in
                identifier_first_requests(account, &expected_instance).into_iter().zip(routes)
            {
                assert!(link.request_token(&request, Some(&before)).is_none());
                let id = EffectId(1);
                link.execute(Effect::Api { id, req: request }, Some(&before));
                let text = next_request(server, end).await;
                let head = text.lines().next().unwrap_or_default();
                assert!(head.starts_with("POST ") && head.contains(route), "{head}");
                assert!(text.contains(account), "another account's request: {text}");
                assert!(
                    !text.to_ascii_lowercase().contains("authorization:"),
                    "{text}"
                );
                assert!(!text.contains("held-session"), "{text}");
                assert!(!text.contains("dropped-session"), "{text}");
            }
            assert!(server.try_recv().is_err(), "one request for each effect");
        }
    }

    /// A delayed identify effect cannot move to another target, even on the same account.
    #[tokio::test]
    async fn identifier_first_effect_refuses_another_instance_before_building_client() {
        let mut parts = TestParts::new();
        let mut link = parts.link(AccountKey::FIRST, &instance());
        let expected_instance = Url::parse("https://selected.example/").expect("selected URL");
        let req = identifier_first_requests("fixture", &expected_instance)
            .into_iter()
            .next()
            .expect("identify request");
        link.execute(Effect::Api { id: EffectId(42), req }, None);
        // The refusal is synchronous: no HTTP client or job was created.
        assert!(link.api.is_none());
        let answer = parts.io_rx.try_recv().expect("local refusal");
        assert!(matches!(
            answer,
            IoEvent::Api {
                key, epoch,
                event: CoreEvent::EffectFailed {
                    id: EffectId(42),
                    error: CoreError::Network(ref message),
                },
            } if key == link.key() && epoch == link.epoch() && message == "sign-in target changed"
        ));
        assert!(parts.io_rx.try_recv().is_err());
    }

    /// #29: a discarded session is ended only on the base URL that issued it, never on another
    /// path of the same origin.
    #[tokio::test]
    async fn a_discarded_login_is_not_revoked_on_another_path_of_its_origin() {
        let mut parts = TestParts::new();
        let listed = Url::parse("http://127.0.0.1:9/a").expect("a URL");
        let issuing = Url::parse("http://127.0.0.1:9/b").expect("a URL");
        let mut link = parts.link(AccountKey::FIRST, &listed);
        let req = ApiRequest::RevokeLogin {
            instance: issuing,
            token: SecretString::from("discarded-session".to_owned()),
        };
        link.execute(Effect::Api { id: EffectId(43), req }, None);
        // The refusal is synchronous: no HTTP client or job was created.
        assert!(link.api.is_none());
        let answer = parts.io_rx.try_recv().expect("local refusal");
        assert!(matches!(
            answer,
            IoEvent::Api {
                key, epoch,
                event: CoreEvent::EffectFailed {
                    id: EffectId(43),
                    error: CoreError::Network(ref message),
                },
            } if key == link.key() && epoch == link.epoch() && message == "sign-in target changed"
        ));
        assert!(parts.io_rx.try_recv().is_err());
    }

    /// A signed-out account that goes to another instance leaves the first one's answers
    /// behind, with no token having changed; other accounts are not touched.
    #[tokio::test]
    async fn an_instance_change_without_a_token_starts_another_epoch() {
        let parts = TestParts::new();
        let other_instance = Url::parse("http://127.0.0.1:10/").expect("a URL");
        let mut link = parts.link(AccountKey::FIRST, &instance());
        let mut neighbour = parts.link(key(2), &instance());
        link.follow(&app(None), Uuid::nil(), None);
        signed_in(&mut neighbour, "neighbour-session");
        let (asked, neighbours) = (link.epoch(), neighbour.epoch());
        assert_eq!(link.api_client(None).instance(), &instance());

        link.follow(&app_on(&other_instance, None), Uuid::nil(), None);
        assert_ne!(link.epoch(), asked);
        let refused = CoreEvent::EffectFailed {
            id: EffectId(1),
            error: CoreError::Unauthorized,
        };
        assert!(link.on_api(asked, api_event()).is_none());
        assert!(link.on_api(asked, refused).is_none());
        assert_eq!(link.api_client(None).instance(), &other_instance);
        assert!(link.origins().allows(&other_instance));
        assert!(!link.origins().allows(&instance()));

        // The same instance again is the same epoch.
        let now = link.epoch();
        link.follow(&app_on(&other_instance, None), Uuid::nil(), None);
        assert_eq!(link.epoch(), now);
        assert!(link.on_api(now, api_event()).is_some());

        assert_eq!(neighbour.epoch(), neighbours);
        assert!(neighbour.on_api(neighbours, api_event()).is_some());
        assert_eq!(neighbour.api_client(None).instance(), &instance());
    }

    /// A refusal that repeats the login or the code does not reach the log.
    #[test]
    fn a_failed_identifier_first_request_is_logged_without_the_servers_words() {
        let words = "ada@example.com cannot use 123456".to_owned();
        let http = CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: words.clone(),
        };
        for error in [http.clone(), CoreError::Decode(words)] {
            for request in identifier_first_requests("ada", &instance()) {
                let logged = logged_error(is_identifier_sign_in(&request), &error);
                assert!(!logged.contains("ada@example.com"), "{logged}");
                assert!(!logged.contains("123456"), "{logged}");
            }
        }
        assert_eq!(logged_error(true, &http), "HTTP 400");
        // Any other request's failure is logged as it always was.
        let other = is_identifier_sign_in(&ApiRequest::Discover);
        assert_eq!(logged_error(other, &http), http.to_string());
    }

    #[tokio::test]
    async fn a_token_goes_only_to_the_links_own_origins() {
        let mut parts = TestParts::new();
        let mut link = parts.link(AccountKey::FIRST, &instance());
        signed_in(&mut link, "first-token");
        assert!(link.origins().allows(&instance()));
        // The same host on another port is another instance (Review Focus 2).
        let other_port = Url::parse("http://127.0.0.1:10/").expect("a URL");
        assert!(!link.origins().allows(&other_port));
        assert!(
            !link
                .origins()
                .allows(&Url::parse("http://localhost:9/").expect("a URL"))
        );

        // A gateway elsewhere is never connected to with the account's token.
        link.execute(
            Effect::ConnectGateway {
                url: Url::parse("ws://127.0.0.1:10/gateway").expect("a URL"),
                token: SecretString::from("first-token".to_owned()),
                e2ee_capable: false,
            },
            None,
        );
        assert!(link.gateway.is_none());
        assert!(matches!(
            parts.io_rx.try_recv(),
            Ok(IoEvent::Client(ClientEvent::Account(
                _,
                CoreEvent::GatewayState(GatewayState::Disconnected)
            )))
        ));
        // The REST client of the account is its instance's.
        let client = link.api_client(Some(SecretString::from("first-token".to_owned())));
        assert_eq!(client.instance(), &instance());
    }
}
