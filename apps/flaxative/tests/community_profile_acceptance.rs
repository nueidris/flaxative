//! Community profiles acceptance (Community profiles plan, Task 13; spec §2, §10): the whole
//! client, end to end, on the in-process `DevServer` playing
//! `fixtures/scenarios/community_profile.toml` (and `community_profile_off.toml`, the same
//! instance without per-community profiles), with a fake open dialog and real files in a
//! temporary directory: no window, no account, no display, no instance.
//!
//! The settings screen is driven as the window drives it (the pattern of
//! `profile_edit_acceptance.rs`): every click is a `flaxative_ui::screens::settings::Message`
//! through `apply_local` and `update_with`, and what it asks of the shell is carried out here
//! as `flaxative_ui::app` does (the open dialog and `LocalFiles::describe` for "Use custom
//! image", the read of the picked file, the naming of the cropped PNG). The store, the runtime
//! (`profile_rt`), REST and the gateway are the real ones. What the server took is read from
//! the devserver's own routes (`GET /users/{me}/profile?guild_id=`, the member media routes)
//! and from the session's `--record` output. A "second client" is a plain `ApiClient` signed
//! in to the same devserver with the session's token: its `PATCH` is what the web app's save
//! would be, and its `GUILD_MEMBER_UPDATE` reaches the runtime's gateway.
//!
//! One test per item of the spec's §2:
//!
//! 1. `the_selector_and_a_community` (items 1, 2)
//! 2. `texts_and_colour_save_and_show_in_that_community_only` (3)
//! 3. `modes_round_trip_through_the_devserver` (4; Review Focus 3)
//! 4. `unsaved_changes_block_the_selector_and_the_tabs` (5)
//! 5. `no_nickname_permission` (6)
//! 6. `off_scenario_saves_only_what_the_server_takes` (7; Review Focus 1)
//! 7. `the_guild_menu_leads_there` (8)
//! 8. `a_change_from_elsewhere` (9)
//! 9. `the_log_holds_no_text` (10; Review Focus 5)
//!
//! The log of the whole test binary is captured (one subscriber) and every test ends by
//! checking all of it so far, so the last test to finish has checked the whole file's run;
//! `the_log_holds_no_text` also checks the recording. Item 1's search box and item 2's line
//! under the selector are drawn by the UI and pinned by `flaxative-ui`'s
//! `settings_profile_scope.rs`; what only the real instance and a second person can show is
//! Charles's checklist, `docs/acceptance/community-profiles.md`.

#![cfg(feature = "devserver")]

use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::desktop_rt::Desktop;
use flaxative::record::REST_FILE;
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::form::{Form, ImageValue};
use flaxative_core::event::SettingsTab;
use flaxative_core::menus::{self, MenuItemKind};
use flaxative_core::profile_edit::ImageSlot;
use flaxative_core::profile_edit::community::{
    AssetChoice, AssetMode, COMMUNITY_PROFILE_UPDATED, CommunityDraft, ProfileScope, draft,
};
use flaxative_core::profiles::ProfileAnchor;
use flaxative_core::selectors::profile as popout;
use flaxative_core::selectors::profile_edit::{self as selectors, CommunityPage};
use flaxative_core::{App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_platform::files::SoundFiles;
use flaxative_ui::files::{Dialogs, LocalFiles, PickedFile, SaveTarget, SoundFileReader};
use flaxative_ui::screens::main::dms::group_settings::Message as CropStep;
use flaxative_ui::screens::settings::{self, Message as Screen, Outcome, profile};
use flaxative_voice::FakeRoom;
use fluxer_api::ApiClient;
use fluxer_devserver::images::{Kind, encode, frames};
use fluxer_proto::{
    MEMBER_AVATAR_UNSET, MEMBER_BANNER_UNSET, MemberProfilePatch, Snowflake, UserProfileQuery,
    UserProfileResponse,
};
use iced::futures::future::BoxFuture;
use serde_json::Value;
use tokio::sync::mpsc;
use uuid::Uuid;

/// The signed-in user (charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// "Forked", where the user may change their nickname.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Big", where they may not.
const BIG: Snowflake = Snowflake(1_554_245_914_976_059_400);
/// #general of Forked.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const STEP: Duration = Duration::from_secs(30);

/// Marks no log line may hold (and the recording no file mark).
const NICK: &str = "NICK-MARK-a41f";
const PRONOUNS: &str = "PRON-MARK-19c";
const BIO: &str = "BIO-MARK-7e2c plays in Forked.";
const FILE_MARK: &str = "FILE-MARK-c3d8";
const ACCENT: u32 = 0x00C0_FFEE;

/// Everything the process logs, at every level, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("trace,hyper=info,h2=info,rustls=info,reqwest=info")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The open dialog: answers each "Use custom image" → "Upload a file" with the next file put
/// in its queue; nothing when the queue is empty.
#[derive(Default)]
struct FakeDialogs {
    queue: Mutex<VecDeque<PathBuf>>,
    asked: Mutex<usize>,
}

impl Dialogs for FakeDialogs {
    fn pick_files(&self, _multiple: bool) -> BoxFuture<'static, Vec<PickedFile>> {
        *self.asked.lock().unwrap() += 1;
        let picked = self.queue.lock().unwrap().pop_front().map(|path| {
            let size = std::fs::metadata(&path).map_or(0, |meta| meta.len());
            PickedFile {
                name: path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                path,
                size,
                content_type: "application/octet-stream".to_owned(),
            }
        });
        Box::pin(async move { picked.into_iter().collect() })
    }

    fn save_file(&self, _suggested: String) -> BoxFuture<'static, SaveTarget> {
        Box::pin(async { SaveTarget::Cancelled })
    }
}

/// The whole runtime on a community profile scenario, recording into its temporary
/// directory, with the settings screen's own state as the window keeps it.
struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    dir: tempfile::TempDir,
    desktop: Desktop,
    dialogs: Arc<FakeDialogs>,
    reader: SoundFiles,
    screen: settings::State,
    /// The last cropped picture the screen handed over to be named.
    cropped: Option<Arc<Vec<u8>>>,
}

impl Rig {
    async fn start(scenario: &str) -> Rig {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let dialogs = Arc::new(FakeDialogs::default());
        let desktop = Desktop::new().with_dialogs(Arc::clone(&dialogs) as Arc<dyn Dialogs>);
        let config = Config {
            devserver: Some(scenario.to_owned()),
            record: Some(dir.path().join("record")),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .with_desktop(desktop.clone())
                .start();
        let mut rig = Rig {
            events,
            handle,
            dir,
            desktop,
            dialogs,
            reader: SoundFiles::new(),
            screen: settings::State::default(),
            cropped: None,
        };
        rig.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.session.user().is_some()
                && app.guilds.by_id.contains_key(&FORKED)
                && app.guilds.by_id.contains_key(&BIG)
        })
        .await;
        rig
    }

    async fn wait_for(&mut self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        let snapshot = AppSnapshot::clone(&snapshot);
        self.sync(&snapshot).await;
        snapshot
    }

    /// The window's `settings::sync` on a new snapshot.
    async fn sync(&mut self, app: &App) {
        for action in settings::sync(&mut self.screen, app) {
            self.send(action).await;
        }
    }

    fn now(&self) -> AppSnapshot {
        self.handle.snapshot()
    }

    async fn send(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime is running");
    }

    /// A click on the settings screen, and what the shell does about it, until the screen
    /// asks nothing more.
    async fn click(&mut self, message: Screen) {
        let mut pending = VecDeque::from([message]);
        while let Some(message) = pending.pop_front() {
            let app = self.now();
            settings::apply_local(&mut self.screen, &message);
            match settings::update_with(&mut self.screen, message, &app) {
                Outcome::None => {}
                Outcome::Action(action) => self.send(action).await,
                Outcome::Actions(actions) => {
                    for action in actions {
                        self.send(action).await;
                    }
                }
                Outcome::PickProfileImage(slot) => {
                    let picked = self.dialogs.pick_files(false).await.into_iter().next();
                    let file = match picked {
                        Some(picked) => self
                            .desktop
                            .describe(vec![picked.path])
                            .await
                            .into_iter()
                            .next(),
                        None => None,
                    };
                    pending.push_back(Screen::Profile(profile::Message::Picked(slot, file)));
                }
                Outcome::ReadProfileImage(request) => {
                    let bytes = self
                        .reader
                        .read(request.path.clone(), request.max)
                        .await
                        .ok()
                        .map(|bytes| Arc::new(bytes.as_slice().to_vec()));
                    pending.push_back(Screen::Profile(profile::Message::Read {
                        slot: request.slot,
                        file: request.file,
                        bytes,
                    }));
                }
                Outcome::KeepCroppedAvatar(png) => {
                    let file = self.desktop.keep_pasted(png.as_ref().clone());
                    self.cropped = Some(png);
                    pending.push_back(Screen::Profile(profile::Message::Cropped(file)));
                }
                other => panic!("the profile page asked for {other:?}"),
            }
        }
    }

    async fn page(&mut self, message: profile::Message) {
        self.click(Screen::Profile(message)).await;
    }

    /// Settings → Profile, on "Global profile".
    async fn open_profile_tab(&mut self) -> AppSnapshot {
        self.send(UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
            .await;
        self.wait_for("the profile tab", |app| {
            app.ui.settings == Some(SettingsTab::MyProfile) && app.profile_edit.form.is_some()
        })
        .await
    }

    /// "Profile type" → `guild`, until its form has loaded.
    async fn choose(&mut self, guild: Snowflake) -> AppSnapshot {
        self.page(profile::Message::Scope(ProfileScope::Community(guild)))
            .await;
        self.loaded(guild).await
    }

    async fn loaded(&mut self, guild: Snowflake) -> AppSnapshot {
        self.wait_for("the community form", |app| {
            app.profile_edit.scope == ProfileScope::Community(guild)
                && matches!(selectors::community(app), Some(CommunityPage::Ready(_)))
        })
        .await
    }

    /// Puts a file called `name` with `bytes` in the open dialog's queue.
    fn offer(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let folder = self.picked_folder();
        std::fs::create_dir_all(&folder).expect("a folder for the picked files");
        let path = folder.join(name);
        std::fs::write(&path, bytes).expect("write the picked file");
        self.dialogs.queue.lock().unwrap().push_back(path.clone());
        path
    }

    fn picked_folder(&self) -> PathBuf {
        self.dir.path().join("picked")
    }

    /// The bar's "Save changes" once the edits are in, and the form clean again.
    async fn save_and_settle(&mut self) -> AppSnapshot {
        self.wait_for("the bar", |app| selectors::bar(app).is_some())
            .await;
        self.click(Screen::ProfileSave).await;
        self.wait_for("the save settled", |app| {
            app.profile_edit
                .community
                .as_ref()
                .is_some_and(|edit| edit.write.is_none())
                && selectors::bar(app).is_none()
        })
        .await
    }

    /// A client of its own on the same devserver, signed in as the same account: the second
    /// client of the checklist.
    fn client(&self, app: &App) -> ApiClient {
        let token = app.session.token().expect("a token").clone();
        ApiClient::new(app.session.instance.clone(), Uuid::nil()).with_token(token)
    }

    /// What the devserver has for the user in `guild`: its `GET /users/{me}/profile`.
    async fn stored(&self, app: &App, guild: Snowflake) -> UserProfileResponse {
        self.client(app)
            .user_profile(
                ME,
                &UserProfileQuery {
                    guild_id: Some(guild),
                    ..UserProfileQuery::default()
                },
            )
            .await
            .expect("the profile")
    }

    /// `GET /media/{path}` of the devserver.
    async fn media(&self, app: &App, path: &str) -> Vec<u8> {
        self.client(app)
            .fetch_media(&format!("{}media/{path}", app.session.instance))
            .await
            .expect("the picture is served")
            .to_vec()
    }

    /// Every REST exchange recorded so far, in order.
    fn rest(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.path().join("record").join(REST_FILE))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .collect()
    }

    /// The recorded `PATCH /guilds/{guild}/members/@me` bodies.
    fn member_patches(&self, guild: Snowflake) -> Vec<Value> {
        let path = format!("/api/v1/guilds/{guild}/members/@me");
        self.rest()
            .into_iter()
            .filter(|line| line["method"] == "PATCH" && line["path"] == path.as_str())
            .map(|line| line["request"].clone())
            .collect()
    }

    /// The recorded `PATCH /users/@me` exchanges: the global profile's saves.
    fn global_patches(&self) -> usize {
        self.rest()
            .iter()
            .filter(|line| line["method"] == "PATCH" && line["path"] == "/api/v1/users/@me")
            .count()
    }

    /// The bodies of the community saves once there are `count` of them.
    async fn member_patches_when(&self, guild: Snowflake, count: usize) -> Vec<Value> {
        for _ in 0..300 {
            let patches = self.member_patches(guild);
            if patches.len() >= count {
                return patches;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{count} community saves were never recorded");
    }

    /// The recorded `GET /users/{me}/profile?guild_id={guild}`.
    fn community_gets(&self, guild: Snowflake) -> usize {
        let path = format!("/api/v1/users/{ME}/profile");
        let guild = guild.to_string();
        self.rest()
            .iter()
            .filter(|line| {
                line["method"] == "GET"
                    && line["path"] == path.as_str()
                    && line["query"]["guild_id"] == guild.as_str()
            })
            .count()
    }
}

/// The members of a recorded body, sorted.
fn members(body: &Value) -> Vec<String> {
    let mut members = body
        .as_object()
        .expect("a JSON body")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    members.sort();
    members
}

/// A picture of `seed` in `content_type`: its bytes.
fn picture(kind: Kind, seed: &str, content_type: &str) -> Vec<u8> {
    let image = frames(kind, seed, false).remove(0);
    encode(&image, content_type).1
}

fn community_form(app: &App) -> &Form<CommunityDraft> {
    app.profile_edit
        .community
        .as_ref()
        .and_then(|edit| edit.form.as_ref())
        .expect("the community form")
}

fn ready(app: &App) -> selectors::CommunityForm {
    match selectors::community(app) {
        Some(CommunityPage::Ready(form)) => *form,
        other => panic!("the community page is not ready: {other:?}"),
    }
}

/// The member list row of `user` in the selected community.
fn member_row(app: &App, user: Snowflake) -> Option<flaxative_ui::screens::main::MemberModel> {
    flaxative_ui::screens::main::model(app)
        .members?
        .members()
        .find(|member| member.user_id == user)
        .cloned()
}

/// The member's flags as the devserver's profile answer has them (`None` is 0).
fn flags(profile: &UserProfileResponse) -> u32 {
    profile
        .guild_member
        .as_ref()
        .and_then(|member| member.profile_flags)
        .unwrap_or(0)
}

fn member_avatar(profile: &UserProfileResponse) -> Option<String> {
    profile
        .guild_member
        .as_ref()
        .and_then(|member| member.avatar.clone())
}

fn member_banner(profile: &UserProfileResponse) -> Option<String> {
    profile
        .guild_member
        .as_ref()
        .and_then(|member| member.banner.clone())
}

/// What the form would be filled with from the devserver's answer now.
fn as_draft(app: &App, profile: &UserProfileResponse) -> CommunityDraft {
    let global = app.session.user().and_then(|me| me.accent_color);
    draft::from_profile(profile, global).expect("a member and its profile")
}

/// Whether `text` holds a run of `len` or more base64 characters (an image's body).
fn has_base64_run(text: &str, len: usize) -> bool {
    let mut run = 0;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '+' || c == '/' {
            run += 1;
            if run >= len {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// The log of the whole binary so far holds none of the marks, no picked file's path, no
/// `data:` URI and no base64 run (spec §2 item 10, §7).
fn assert_clean_log(picked: &Path) {
    let text = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    assert!(!text.is_empty(), "the log was captured");
    for mark in ["NICK-MARK", "PRON-MARK", "BIO-MARK", FILE_MARK] {
        assert!(!text.contains(mark), "{mark} is in the log");
    }
    assert!(
        !text.contains(picked.to_string_lossy().as_ref()),
        "a picked file's path is in the log"
    );
    assert!(!text.contains("data:image"), "a data: URI is in the log");
    assert!(!has_base64_run(&text, 120), "a base64 run is in the log");
}

/// The recording holds no picked file's name or path and no image body. (Saved texts are
/// recorded as any text the server sends is, Profile spec §10.4.)
fn assert_clean_recording(dir: &Path) {
    let record = dir.join("record");
    let rest = std::fs::read_to_string(record.join(REST_FILE)).unwrap_or_default();
    let gateway =
        std::fs::read_to_string(record.join(flaxative::record::GATEWAY_FILE)).unwrap_or_default();
    assert!(!rest.is_empty(), "the session was recorded");
    let picked = dir.join("picked");
    for text in [&rest, &gateway] {
        assert!(!text.contains(FILE_MARK), "a file name is recorded");
        assert!(
            !text.contains(picked.to_string_lossy().as_ref()),
            "a picked file's path is recorded"
        );
        assert!(!has_base64_run(text, 120), "an image's bytes are recorded");
    }
}

/// Items 1 and 2: "Profile type" on "Global profile" with the communities in the rail's
/// order; a community chosen loads afresh what it has now, under its own title, without the
/// global profile's own rows.
#[tokio::test(flavor = "multi_thread")]
async fn the_selector_and_a_community() {
    let mut rig = Rig::start("community_profile").await;
    // What Forked has before the page opens, set by the second client.
    let app = rig.now();
    rig.client(&app)
        .update_own_member_profile(
            FORKED,
            &MemberProfilePatch {
                nick: Some(Some("Forked Charlie".to_owned())),
                pronouns: Some(Some("they/them".to_owned())),
                ..MemberProfilePatch::default()
            },
        )
        .await
        .expect("the second client's save");

    let app = rig.open_profile_tab().await;
    let row = selectors::scope_row(&app);
    assert_eq!(row.selected, ProfileScope::Global, "on Global profile");
    assert!(!row.disabled);
    let order: Vec<Snowflake> = row.communities.iter().map(|c| c.guild_id).collect();
    assert_eq!(
        order,
        flaxative_core::selectors::sidebar::guild_order(&app),
        "the rail's order"
    );
    assert!(order.contains(&FORKED) && order.contains(&BIG));
    assert!(selectors::community(&app).is_none(), "the global page");
    let gets = rig.community_gets(FORKED);

    // Forked: a fresh GET, then its form.
    let app = rig.choose(FORKED).await;
    assert_eq!(rig.community_gets(FORKED), gets + 1, "asked for afresh");
    let form = ready(&app);
    assert_eq!(
        profile::customization_title(Some(&form.guild_name)),
        format!(
            "Profile customization for {}",
            app.guilds.by_id[&FORKED].guild.name
        )
    );
    assert_eq!(form.nick, "Forked Charlie", "what the community has now");
    assert_eq!(form.pronouns, "they/them");
    let stored = rig.stored(&app, FORKED).await;
    assert_eq!(community_form(&app).draft, as_draft(&app, &stored));
    assert!(
        form.rights.per_guild,
        "the scenario grants per-community profiles"
    );
    assert!(form.can_change_nick);
    // The global profile's own rows are not in the page (the Badges panel, the rest is
    // `settings_profile_scope.rs`'s).
    assert!(profile::hidden(
        &app,
        SettingsTab::MyProfile,
        "profile-badges"
    ));
    assert!(
        !settings::model(&app)
            .panels
            .iter()
            .any(|panel| matches!(panel, settings::Panel::ProfileBadges(_)))
    );
    assert!(rig.member_patches(FORKED).is_empty(), "nothing sent");
    assert_clean_log(&rig.picked_folder());
}

/// Item 3: a nickname, pronouns, a bio and a colour saved in one request to Forked; the
/// member list and the popout there show them; Big and the global profile are unchanged.
#[tokio::test(flavor = "multi_thread")]
async fn texts_and_colour_save_and_show_in_that_community_only() {
    let mut rig = Rig::start("community_profile").await;
    rig.send(UserAction::SelectGuild(Some(FORKED))).await;
    rig.send(UserAction::SelectChannel(GENERAL)).await;
    let app = rig
        .wait_for("the member list", |app| member_row(app, ME).is_some())
        .await;
    let big_before = rig.stored(&app, BIG).await;
    let me_before = app.session.user().expect("me").clone();

    rig.open_profile_tab().await;
    rig.choose(FORKED).await;
    rig.page(profile::Message::Nick(NICK.to_owned())).await;
    rig.page(profile::Message::CommunityPronouns(PRONOUNS.to_owned()))
        .await;
    rig.page(profile::Message::CommunityBio(BIO.to_owned()))
        .await;
    rig.page(profile::Message::CommunityAccent(ACCENT)).await;
    let app = rig
        .wait_for("the four edits", |app| {
            app.profile_edit
                .community
                .as_ref()
                .and_then(|edit| edit.form.as_ref())
                .is_some_and(|form| form.draft.accent_color == Some(ACCENT))
        })
        .await;
    let preview = selectors::preview(&app);
    assert_eq!(preview.display_name, NICK);
    assert_eq!(preview.bio.as_deref(), Some(BIO));
    assert_eq!(preview.pronouns.as_deref(), Some(PRONOUNS));
    assert_eq!(preview.accent, ACCENT);
    assert!(
        rig.member_patches(FORKED).is_empty(),
        "typing sends nothing"
    );

    let app = rig.save_and_settle().await;
    let patches = rig.member_patches_when(FORKED, 1).await;
    assert_eq!(patches.len(), 1, "one request");
    assert_eq!(
        members(&patches[0]),
        ["accent_color", "bio", "nick", "pronouns"],
        "only the changed members"
    );
    assert_eq!(rig.global_patches(), 0, "never the global profile");
    assert_eq!(app.admin.toast.as_deref(), Some(COMMUNITY_PROFILE_UPDATED));
    let stored = rig.stored(&app, FORKED).await;
    assert_eq!(
        stored.guild_member.as_ref().and_then(|m| m.nick.as_deref()),
        Some(NICK)
    );
    let member_profile = stored.guild_member_profile.as_ref().expect("a profile");
    assert_eq!(member_profile.bio.as_deref(), Some(BIO));
    assert_eq!(member_profile.pronouns.as_deref(), Some(PRONOUNS));
    assert_eq!(
        community_form(&app).draft,
        as_draft(&app, &stored),
        "saved is saved"
    );

    // Others in Forked: the member list row (from GUILD_MEMBER_UPDATE), the popout there.
    rig.wait_for("the row's nickname", |app| {
        member_row(app, ME).is_some_and(|row| row.name == NICK)
    })
    .await;
    rig.send(UserAction::OpenProfile {
        user_id: ME,
        guild_id: Some(FORKED),
        anchor: ProfileAnchor::default(),
    })
    .await;
    let app = rig
        .wait_for("the popout in Forked", |app| {
            popout::popout(app).is_some_and(|card| card.bio.as_deref() == Some(BIO))
        })
        .await;
    let card = popout::popout(&app).expect("the popout");
    assert_eq!(card.display_name, NICK);
    assert_eq!(card.pronouns.as_deref(), Some(PRONOUNS));
    assert_eq!(card.accent, ACCENT);
    rig.send(UserAction::CloseProfile).await;

    // Big and the global profile: unchanged.
    let big_after = rig.stored(&app, BIG).await;
    assert_eq!(
        serde_json::to_value(&big_after.guild_member).unwrap(),
        serde_json::to_value(&big_before.guild_member).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&big_after.guild_member_profile).unwrap(),
        serde_json::to_value(&big_before.guild_member_profile).unwrap()
    );
    let me_after = app.session.user().expect("me");
    assert_eq!(me_after.bio, me_before.bio);
    assert_eq!(me_after.pronouns, me_before.pronouns);
    assert_eq!(me_after.accent_color, me_before.accent_color);
    assert_eq!(me_after.global_name, me_before.global_name);
    assert_clean_log(&rig.picked_folder());
}

/// Item 4 (Review Focus 3): "Use custom image" through the source picker and the crop step,
/// then "Don't show", then "Use global profile", for the avatar and the banner; after each
/// save the member's hash and flags on the devserver are what the form says.
#[tokio::test(flavor = "multi_thread")]
#[allow(clippy::too_many_lines)]
async fn modes_round_trip_through_the_devserver() {
    let mut rig = Rig::start("community_profile").await;
    rig.open_profile_tab().await;
    let app = rig.choose(FORKED).await;
    assert_eq!(ready(&app).avatar, AssetMode::Inherit);
    assert_eq!(ready(&app).banner, AssetMode::Inherit);

    // Custom avatar: the source picker, the dialog, the round crop.
    let png = picture(Kind::Avatar, "community-avatar", "image/png");
    rig.offer(&format!("{FILE_MARK}-avatar.png"), &png);
    rig.page(profile::Message::Mode(ImageSlot::Avatar, AssetMode::Custom))
        .await;
    assert_eq!(
        rig.screen.profile.source,
        Some(ImageSlot::Avatar),
        "the source picker"
    );
    rig.page(profile::Message::UploadFile).await;
    assert!(rig.screen.profile.crop.is_some(), "the crop step");
    rig.page(profile::Message::Crop(CropStep::CropZoom(1.5)))
        .await;
    rig.page(profile::Message::Crop(CropStep::CropSave)).await;
    let cropped = rig.cropped.clone().expect("the cropped PNG");
    let app = rig
        .wait_for("a picked avatar", |app| {
            app.profile_edit
                .community
                .as_ref()
                .and_then(|edit| edit.form.as_ref())
                .is_some_and(|form| {
                    matches!(
                        form.draft.avatar,
                        AssetChoice::Custom(ImageValue::Picked(_))
                    )
                })
        })
        .await;
    assert!(
        profile::pictures(&rig.screen.profile, &app)
            .avatar
            .is_some(),
        "the preview draws the picked picture"
    );
    let app = rig.save_and_settle().await;
    let body = &rig.member_patches_when(FORKED, 1).await[0];
    assert_eq!(members(body), ["avatar"]);
    assert!(
        body["avatar"]
            .as_str()
            .is_some_and(|uri| uri.starts_with("data:image/png;base64,")),
        "a data: URI"
    );
    let stored = rig.stored(&app, FORKED).await;
    let hash = member_avatar(&stored).expect("a community avatar");
    assert_eq!(flags(&stored), 0);
    let served = rig
        .media(
            &app,
            &format!("guilds/{FORKED}/users/{ME}/avatars/{hash}.webp"),
        )
        .await;
    assert!(served == *cropped, "the cropped PNG, byte for byte");
    assert_eq!(ready(&app).avatar, AssetMode::Custom);
    assert_eq!(community_form(&app).draft, as_draft(&app, &stored));
    let big = rig.stored(&app, BIG).await;
    assert_eq!(member_avatar(&big), None, "in that community only");

    // "Don't show": the default avatar there.
    rig.page(profile::Message::Mode(ImageSlot::Avatar, AssetMode::Unset))
        .await;
    let app = rig.save_and_settle().await;
    let body = &rig.member_patches_when(FORKED, 2).await[1];
    assert_eq!(members(body), ["avatar", "profile_flags"]);
    assert_eq!(body["avatar"], Value::Null);
    assert_eq!(body["profile_flags"], MEMBER_AVATAR_UNSET);
    let stored = rig.stored(&app, FORKED).await;
    assert_eq!(member_avatar(&stored), None);
    assert_eq!(flags(&stored), MEMBER_AVATAR_UNSET);
    assert_eq!(ready(&app).avatar, AssetMode::Unset);
    assert_eq!(community_form(&app).draft, as_draft(&app, &stored));

    // "Use global profile": the flag goes.
    rig.page(profile::Message::Mode(
        ImageSlot::Avatar,
        AssetMode::Inherit,
    ))
    .await;
    let app = rig.save_and_settle().await;
    let body = &rig.member_patches_when(FORKED, 3).await[2];
    assert_eq!(body["profile_flags"], Value::Null);
    assert!(body.get("nick").is_none() && body.get("bio").is_none());
    let stored = rig.stored(&app, FORKED).await;
    assert_eq!(member_avatar(&stored), None);
    assert_eq!(flags(&stored), 0);
    assert_eq!(ready(&app).avatar, AssetMode::Inherit);
    assert_eq!(community_form(&app).draft, as_draft(&app, &stored));

    // The banner: custom (cropped 17:6), "Don't show" (the accent colour only), global.
    let banner = picture(Kind::Banner, "community-banner", "image/png");
    rig.offer(&format!("{FILE_MARK}-banner.png"), &banner);
    rig.page(profile::Message::Mode(ImageSlot::Banner, AssetMode::Custom))
        .await;
    rig.page(profile::Message::UploadFile).await;
    assert!(rig.screen.profile.crop.is_some(), "the banner's crop step");
    rig.page(profile::Message::Crop(CropStep::CropSave)).await;
    let cropped = rig.cropped.clone().expect("the cropped banner");
    let app = rig.save_and_settle().await;
    let body = &rig.member_patches_when(FORKED, 4).await[3];
    assert_eq!(members(body), ["banner"]);
    let stored = rig.stored(&app, FORKED).await;
    let hash = member_banner(&stored).expect("a community banner");
    let served = rig
        .media(
            &app,
            &format!("guilds/{FORKED}/users/{ME}/banners/{hash}.webp"),
        )
        .await;
    assert!(served == *cropped, "the cropped banner, byte for byte");
    assert_eq!(community_form(&app).draft, as_draft(&app, &stored));

    rig.page(profile::Message::Mode(ImageSlot::Banner, AssetMode::Unset))
        .await;
    let app = rig.save_and_settle().await;
    let stored = rig.stored(&app, FORKED).await;
    assert_eq!(member_banner(&stored), None);
    assert_eq!(flags(&stored), MEMBER_BANNER_UNSET);
    assert!(
        selectors::preview(&app).banner.is_none(),
        "the accent colour only"
    );
    assert_eq!(community_form(&app).draft, as_draft(&app, &stored));

    rig.page(profile::Message::Mode(
        ImageSlot::Banner,
        AssetMode::Inherit,
    ))
    .await;
    let app = rig.save_and_settle().await;
    let stored = rig.stored(&app, FORKED).await;
    assert_eq!(flags(&stored), 0);
    assert_eq!(ready(&app).banner, AssetMode::Inherit);
    assert_eq!(community_form(&app).draft, as_draft(&app, &stored));
    assert_eq!(rig.global_patches(), 0, "never the global profile");
    assert_clean_log(&rig.picked_folder());
}

/// Item 5: with unsaved changes the selector is greyed and refuses, and another tab, the
/// close button and Escape flash the bar.
#[tokio::test(flavor = "multi_thread")]
async fn unsaved_changes_block_the_selector_and_the_tabs() {
    let mut rig = Rig::start("community_profile").await;
    rig.open_profile_tab().await;
    rig.choose(FORKED).await;
    rig.page(profile::Message::CommunityPronouns(PRONOUNS.to_owned()))
        .await;
    let app = rig
        .wait_for("the bar", |app| selectors::bar(app).is_some())
        .await;
    assert!(
        selectors::scope_row(&app).disabled,
        "the selector is greyed"
    );
    let flash = selectors::bar(&app).expect("the bar").flash;

    rig.page(profile::Message::Scope(ProfileScope::Community(BIG)))
        .await;
    rig.page(profile::Message::Scope(ProfileScope::Global))
        .await;
    rig.click(Screen::SelectTab(SettingsTab::Appearance)).await;
    rig.click(Screen::Close).await;
    assert!(
        !profile::takes_escape(&rig.screen.profile, &rig.now()),
        "Escape is the screen's: it closes"
    );
    rig.click(Screen::Close).await;
    let app = rig
        .wait_for("five flashes", |app| {
            selectors::bar(app).is_some_and(|bar| bar.flash == flash + 5)
        })
        .await;
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile), "still here");
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(FORKED));
    assert_eq!(
        community_form(&app).draft.pronouns,
        PRONOUNS,
        "the draft untouched"
    );

    // Reset: the selector works again.
    rig.click(Screen::ProfileReset).await;
    rig.wait_for("clean", |app| {
        selectors::bar(app).is_none() && !selectors::scope_row(app).disabled
    })
    .await;
    rig.choose(BIG).await;
    assert!(rig.member_patches(FORKED).is_empty() && rig.member_patches(BIG).is_empty());
    assert_clean_log(&rig.picked_folder());
}

/// Item 6: in Big the user may not change their nickname: the field is greyed and cannot
/// become dirty; the rest saves.
#[tokio::test(flavor = "multi_thread")]
async fn no_nickname_permission() {
    let mut rig = Rig::start("community_profile").await;
    rig.open_profile_tab().await;
    let app = rig.choose(BIG).await;
    let form = ready(&app);
    assert!(
        !form.can_change_nick,
        "\"You can't change your nickname here\""
    );
    let nick = form.nick.clone();

    rig.page(profile::Message::Nick(NICK.to_owned())).await;
    rig.page(profile::Message::CommunityPronouns(PRONOUNS.to_owned()))
        .await;
    let app = rig
        .wait_for("the pronouns", |app| {
            app.profile_edit
                .community
                .as_ref()
                .and_then(|edit| edit.form.as_ref())
                .is_some_and(|form| form.draft.pronouns == PRONOUNS)
        })
        .await;
    assert_eq!(
        community_form(&app).draft.nick,
        nick,
        "the nickname did not change"
    );

    let app = rig.save_and_settle().await;
    let body = &rig.member_patches_when(BIG, 1).await[0];
    assert_eq!(members(body), ["pronouns"]);
    let stored = rig.stored(&app, BIG).await;
    assert_eq!(
        stored
            .guild_member_profile
            .as_ref()
            .and_then(|profile| profile.pronouns.as_deref()),
        Some(PRONOUNS)
    );
    assert_eq!(community_form(&app).draft, as_draft(&app, &stored));
    assert_eq!(app.admin.toast.as_deref(), Some(COMMUNITY_PROFILE_UPDATED));
    assert_clean_log(&rig.picked_folder());
}

/// Item 7 (Review Focus 1): without per-community profiles, nothing the server would drop can
/// become dirty; the nickname, the pronouns and "Don't show" save, and a fresh fetch from the
/// devserver afterwards is exactly the form.
#[tokio::test(flavor = "multi_thread")]
async fn off_scenario_saves_only_what_the_server_takes() {
    let mut rig = Rig::start("community_profile_off").await;
    rig.open_profile_tab().await;
    let app = rig.choose(FORKED).await;
    let form = ready(&app);
    assert!(!form.rights.per_guild, "the notice shows");
    assert!(form.rights.custom_avatar() && !form.rights.custom_banner());
    let before = community_form(&app).draft.clone();

    // The banner's "Use custom image" opens nothing; the bio and the colour do not change.
    rig.page(profile::Message::Change(ImageSlot::Banner)).await;
    assert_eq!(rig.screen.profile.source, None, "no source picker");
    rig.page(profile::Message::UploadFile).await;
    assert_eq!(*rig.dialogs.asked.lock().unwrap(), 0, "no dialog");
    rig.page(profile::Message::CommunityBio(BIO.to_owned()))
        .await;
    rig.page(profile::Message::CommunityAccent(ACCENT)).await;
    // The nickname, the pronouns and "Don't show" do.
    rig.page(profile::Message::Nick(NICK.to_owned())).await;
    rig.page(profile::Message::CommunityPronouns(PRONOUNS.to_owned()))
        .await;
    rig.page(profile::Message::Mode(ImageSlot::Avatar, AssetMode::Unset))
        .await;
    rig.page(profile::Message::Mode(ImageSlot::Banner, AssetMode::Unset))
        .await;
    let app = rig
        .wait_for("the banner unset", |app| {
            app.profile_edit
                .community
                .as_ref()
                .and_then(|edit| edit.form.as_ref())
                .is_some_and(|form| form.draft.banner == AssetChoice::Unset)
        })
        .await;
    let draft = &community_form(&app).draft;
    assert_eq!(draft.bio, before.bio, "the bio cannot change");
    assert_eq!(draft.accent_color, before.accent_color, "nor the colour");
    assert_eq!(draft.nick, NICK);
    assert_eq!(draft.pronouns, PRONOUNS);
    assert_eq!(draft.avatar, AssetChoice::Unset);

    let app = rig.save_and_settle().await;
    let body = &rig.member_patches_when(FORKED, 1).await[0];
    let sent = members(body);
    assert!(!sent.contains(&"bio".to_owned()) && !sent.contains(&"accent_color".to_owned()));
    assert_eq!(
        body["profile_flags"],
        MEMBER_AVATAR_UNSET | MEMBER_BANNER_UNSET
    );
    let stored = rig.stored(&app, FORKED).await;
    assert_eq!(
        community_form(&app).draft,
        as_draft(&app, &stored),
        "\"saved\" means the server has it"
    );
    assert_eq!(community_form(&app).draft.nick, NICK);
    assert_eq!(flags(&stored), MEMBER_AVATAR_UNSET | MEMBER_BANNER_UNSET);
    assert_clean_log(&rig.picked_folder());
}

/// Item 8: the guild menu's "Edit community profile" opens Settings → Profile on that
/// community; while a form is dirty it opens the waiting draft and flashes the bar.
#[tokio::test(flavor = "multi_thread")]
async fn the_guild_menu_leads_there() {
    let mut rig = Rig::start("community_profile").await;
    let app = rig.now();
    assert!(
        !app.cosmetics_supported(),
        "no member cosmetics: the row leads to the page"
    );
    let action = |app: &App, guild: Snowflake| {
        let menu = menus::guild(app, guild);
        let item = menu
            .groups
            .iter()
            .flatten()
            .find(|item| item.id.as_str() == "edit-community-profile")
            .expect("Edit community profile")
            .clone();
        assert_eq!(item.label, "Edit community profile");
        match item.kind {
            MenuItemKind::Action(action) => action,
            other => panic!("not a plain row: {other:?}"),
        }
    };
    let open = action(&app, FORKED);
    assert!(matches!(open, UserAction::OpenCommunityProfile(FORKED)));
    rig.send(open).await;
    let app = rig.loaded(FORKED).await;
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(
        selectors::scope_row(&app).selected,
        ProfileScope::Community(FORKED)
    );

    // Dirty: the menu of Big opens the waiting draft and flashes; the scope stays.
    rig.page(profile::Message::CommunityPronouns(PRONOUNS.to_owned()))
        .await;
    let app = rig
        .wait_for("the bar", |app| selectors::bar(app).is_some())
        .await;
    let flash = selectors::bar(&app).expect("the bar").flash;
    let open = action(&rig.now(), BIG);
    rig.send(open).await;
    let app = rig
        .wait_for("a flash", |app| {
            selectors::bar(app).is_some_and(|bar| bar.flash == flash + 1)
        })
        .await;
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(FORKED));
    assert_eq!(community_form(&app).draft.pronouns, PRONOUNS);
    assert_clean_log(&rig.picked_folder());
}

/// Item 9: a change saved by another client while the page is open: a clean form follows; a
/// dirty one keeps the fields the user touched and takes the rest. A change of only the bio
/// or the pronouns (whose `GUILD_MEMBER_UPDATE` carries an unchanged member) is followed too.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_from_elsewhere() {
    let mut rig = Rig::start("community_profile").await;
    rig.open_profile_tab().await;
    let app = rig.choose(FORKED).await;
    let other = rig.client(&app);
    let nick_before = community_form(&app).server.nick.clone();

    // Clean, only the bio and the pronouns: the form follows.
    other
        .update_own_member_profile(
            FORKED,
            &MemberProfilePatch {
                bio: Some(Some("Only the bio, from the web app.".to_owned())),
                pronouns: Some(Some("xe/xem".to_owned())),
                ..MemberProfilePatch::default()
            },
        )
        .await
        .expect("the other client's bio-only save");
    let app = rig
        .wait_for("the bio-only change is followed", |app| {
            app.profile_edit
                .community
                .as_ref()
                .and_then(|edit| edit.form.as_ref())
                .is_some_and(|form| {
                    form.draft.bio == "Only the bio, from the web app."
                        && form.draft.pronouns == "xe/xem"
                })
        })
        .await;
    assert_eq!(community_form(&app).server.nick, nick_before);
    assert!(selectors::bar(&app).is_none(), "still clean");

    // Clean, the nickname and the bio: everything follows.
    other
        .update_own_member_profile(
            FORKED,
            &MemberProfilePatch {
                nick: Some(Some("Web Charlie".to_owned())),
                bio: Some(Some("Saved in the web app.".to_owned())),
                ..MemberProfilePatch::default()
            },
        )
        .await
        .expect("the other client's save");
    let app = rig
        .wait_for("the form follows", |app| {
            app.profile_edit
                .community
                .as_ref()
                .and_then(|edit| edit.form.as_ref())
                .is_some_and(|form| {
                    form.draft.nick == "Web Charlie" && form.draft.bio == "Saved in the web app."
                })
        })
        .await;
    assert!(selectors::bar(&app).is_none(), "still clean");

    // Dirty: the touched nickname stays, the bio follows.
    rig.page(profile::Message::Nick(NICK.to_owned())).await;
    rig.wait_for("dirty", |app| selectors::bar(app).is_some())
        .await;
    other
        .update_own_member_profile(
            FORKED,
            &MemberProfilePatch {
                nick: Some(Some("Web Charlie 2".to_owned())),
                bio: Some(Some("Saved in the web app again.".to_owned())),
                ..MemberProfilePatch::default()
            },
        )
        .await
        .expect("the other client's second save");
    let app = rig
        .wait_for("the bio follows", |app| {
            app.profile_edit
                .community
                .as_ref()
                .and_then(|edit| edit.form.as_ref())
                .is_some_and(|form| form.draft.bio == "Saved in the web app again.")
        })
        .await;
    let form = community_form(&app);
    assert_eq!(
        form.draft.nick, NICK,
        "the touched field keeps the user's text"
    );
    assert_eq!(form.server.nick, "Web Charlie 2");
    assert!(selectors::bar(&app).is_some(), "the bar stays");

    // Dirty, only the bio: it follows under the typed nickname.
    other
        .update_own_member_profile(
            FORKED,
            &MemberProfilePatch {
                bio: Some(Some("Only the bio again.".to_owned())),
                ..MemberProfilePatch::default()
            },
        )
        .await
        .expect("the other client's second bio-only save");
    let app = rig
        .wait_for("the bio-only change is followed under the draft", |app| {
            app.profile_edit
                .community
                .as_ref()
                .and_then(|edit| edit.form.as_ref())
                .is_some_and(|form| form.draft.bio == "Only the bio again.")
        })
        .await;
    let form = community_form(&app);
    assert_eq!(form.draft.nick, NICK, "the typed nickname stays");
    assert_eq!(form.server.nick, "Web Charlie 2");
    assert!(selectors::bar(&app).is_some(), "the bar stays");
    assert!(
        rig.member_patches(FORKED).is_empty(),
        "this client sent nothing"
    );
    assert_clean_log(&rig.picked_folder());
}

/// Item 10 (Review Focus 5): a save of every text and both pictures, then the log of the
/// whole binary so far and this session's recording hold no text, no picked file's name or
/// path, no `data:` URI and no base64.
#[tokio::test(flavor = "multi_thread")]
async fn the_log_holds_no_text() {
    let mut rig = Rig::start("community_profile").await;
    rig.open_profile_tab().await;
    rig.choose(FORKED).await;
    rig.offer(
        &format!("{FILE_MARK}-avatar.png"),
        &picture(Kind::Avatar, "log-avatar", "image/png"),
    );
    rig.offer(
        &format!("{FILE_MARK}-banner.png"),
        &picture(Kind::Banner, "log-banner", "image/png"),
    );
    rig.page(profile::Message::Nick(NICK.to_owned())).await;
    rig.page(profile::Message::CommunityPronouns(PRONOUNS.to_owned()))
        .await;
    rig.page(profile::Message::CommunityBio(BIO.to_owned()))
        .await;
    for slot in [ImageSlot::Avatar, ImageSlot::Banner] {
        rig.page(profile::Message::Mode(slot, AssetMode::Custom))
            .await;
        rig.page(profile::Message::UploadFile).await;
        rig.page(profile::Message::Crop(CropStep::CropSave)).await;
    }
    rig.wait_for("both pictures picked", |app| {
        app.profile_edit
            .community
            .as_ref()
            .and_then(|edit| edit.form.as_ref())
            .is_some_and(|form| {
                matches!(
                    form.draft.avatar,
                    AssetChoice::Custom(ImageValue::Picked(_))
                ) && matches!(
                    form.draft.banner,
                    AssetChoice::Custom(ImageValue::Picked(_))
                )
            })
    })
    .await;
    let app = rig.save_and_settle().await;
    let body = &rig.member_patches_when(FORKED, 1).await[0];
    assert_eq!(
        members(body),
        ["avatar", "banner", "bio", "nick", "pronouns"]
    );
    let stored = rig.stored(&app, FORKED).await;
    assert!(member_avatar(&stored).is_some() && member_banner(&stored).is_some());
    // The form's `Debug` (what a log line of the store could print) shows lengths only.
    let debug = format!("{:?}", community_form(&app));
    assert!(!debug.contains("MARK"), "Debug of the form holds no text");
    assert_clean_log(&rig.picked_folder());
    assert_clean_recording(rig.dir.path());
}
