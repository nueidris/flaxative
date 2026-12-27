//! The updater's core (Text chat 71, update §4): settings, the status machine, the checks and
//! their schedule, the download and apply rules, and the selectors the header button, the
//! Updates settings and the client info footer read. Nothing here performs I/O: the feed's
//! answers are manifests parsed from `fixtures/update/`.

use std::time::Duration;

use flaxative_core::MachineSettings;
use flaxative_core::selectors::{
    UpdateButtonModel, UpdateIcon, client_info, update_button, update_settings,
};
use flaxative_core::update::{
    BuildInfo, CHECK_INTERVAL, DisabledReason, DownloadTo, DownloadedFile, InstallCapability,
    ManualReason, UpdateAction, UpdateCommand, UpdateError, UpdateEvent, UpdatePhase,
    UpdateSettings, UpdateStatus,
};
use flaxative_core::voice::VoiceEvent;
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    TimerId, UserAction,
};
use fluxer_proto::update::{
    AssetKind, Channel, Manifest, PlatformKey, ReleaseVersion, parse_manifest,
};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const NIGHTLY: &[u8] = include_bytes!("../../../fixtures/update/nightly_v1.json");
const STABLE: &[u8] = include_bytes!("../../../fixtures/update/stable_v1.json");
const FEED: &str = "https://git.forked.io/charles/fluxer-native/releases/download/update-feed/";

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);

/// The commit this test build pretends to be (`GIT_SHA`, 12 hex).
const BUILD_COMMIT: &str = "0123456789ab";

fn v(text: &str) -> ReleaseVersion {
    text.parse().expect("a release version")
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

fn loaded(app: &mut App, settings: LocalSettings) {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
}

fn build(version: Option<&str>) -> BuildInfo {
    BuildInfo {
        version: version.map(v),
        channel: Channel::Nightly,
        commit: BUILD_COMMIT.to_owned(),
        platform: Some(PlatformKey::LinuxX86_64),
    }
}

fn update(app: &mut App, event: UpdateEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Update(event))
}

fn act(app: &mut App, action: UpdateAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Update(action)))
}

fn started_with(app: &mut App, build: BuildInfo, install: InstallCapability) -> Vec<Effect> {
    update(
        app,
        UpdateEvent::Started {
            build,
            install,
            install_location: None,
            now_ms: 1_000,
        },
    )
}

/// A release build (2026.1101.7, nightly) that can update in place, settings loaded.
fn started(install: InstallCapability) -> (App, Vec<Effect>) {
    let mut app = new_app();
    loaded(&mut app, settings());
    let effects = started_with(&mut app, build(Some("2026.1101.7")), install);
    (app, effects)
}

#[test]
fn missing_feed_disables_checks_and_keeps_the_releases_link_available() {
    let (mut app, _) = started(InstallCapability::Manual(ManualReason::Unsupported));
    assert!(update(&mut app, UpdateEvent::FeedUnavailable).is_empty());
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Disabled(DisabledReason::NoFeed)
    );
    assert!(act(&mut app, UpdateAction::CheckNow).is_empty());
    assert!(matches!(
        act(&mut app, UpdateAction::OpenReleases).as_slice(),
        [Effect::OpenUrl(url)] if url.as_str() == "https://github.com/nueidris/flaxative/releases"
    ));
}

fn schedules(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn commands(effects: &[Effect]) -> Vec<&UpdateCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Update(command) => Some(command),
            _ => None,
        })
        .collect()
}

fn the_timer(effects: &[Effect]) -> TimerId {
    match schedules(effects).as_slice() {
        [(id, _)] => *id,
        other => panic!("expected one timer, got {other:?}"),
    }
}

/// Fires the pending check timer and returns the effects.
fn fire_check(app: &mut App) -> Vec<Effect> {
    let id = app.machine.update.next_check.expect("a check is scheduled");
    app.apply(CoreEvent::Timer(id))
}

fn manifest(bytes: &[u8], channel: Channel) -> Manifest {
    parse_manifest(bytes, &Url::parse(FEED).expect("feed URL"), channel).expect("fixture parses")
}

/// The nightly fixture (2026.1113.412, a commit that is not the build's).
fn nightly() -> Manifest {
    manifest(NIGHTLY, Channel::Nightly)
}

fn with_version(mut manifest: Manifest, version: &str) -> Manifest {
    manifest.version = v(version);
    manifest
}

fn checked(
    app: &mut App,
    channel: Channel,
    result: Result<Option<Manifest>, UpdateError>,
) -> Vec<Effect> {
    update(
        app,
        UpdateEvent::Checked {
            channel,
            result,
            now_ms: 20_000,
        },
    )
}

/// Started, first check fired and answered with `manifest`.
fn offered(install: InstallCapability, automatic: bool, manifest: Manifest) -> (App, Vec<Effect>) {
    let mut app = new_app();
    let mut local = settings();
    local.update.automatic = automatic;
    loaded(&mut app, local);
    started_with(&mut app, build(Some("2026.1101.7")), install);
    fire_check(&mut app);
    let effects = checked(&mut app, Channel::Nightly, Ok(Some(manifest)));
    (app, effects)
}

fn downloaded(app: &mut App, version: &str) -> Vec<Effect> {
    update(
        app,
        UpdateEvent::Downloaded(Ok(DownloadedFile {
            version: v(version),
            location_display: "~/Downloads/Flaxative.AppImage".to_owned(),
        })),
    )
}

fn saved_settings(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

// --- start and schedule -------------------------------------------------------------------

#[test]
fn dev_build_is_disabled_and_schedules_nothing() {
    let mut app = new_app();
    loaded(&mut app, settings());
    let effects = started_with(&mut app, build(None), InstallCapability::Restart);
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Disabled(DisabledReason::DevBuild)
    );
    assert!(schedules(&effects).is_empty(), "{effects:?}");
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert!(app.machine.update.next_check.is_none());
    // A manual check does nothing either.
    assert!(commands(&act(&mut app, UpdateAction::CheckNow)).is_empty());
}

#[test]
fn first_check_is_scheduled_after_start() {
    let (mut app, effects) = started(InstallCapability::Restart);
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Idle {
            last_checked_ms: None
        }
    );
    let (id, after) = schedules(&effects)[0];
    assert_eq!(after, Duration::from_secs(10));
    assert_eq!(app.machine.update.next_check, Some(id));
    let effects = app.apply(CoreEvent::Timer(id));
    assert!(
        matches!(
            commands(&effects).as_slice(),
            [UpdateCommand::Check {
                channel: Channel::Nightly
            }]
        ),
        "{effects:?}"
    );
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Checking { manual: false }
    );
}

#[test]
fn checks_repeat_every_two_hours() {
    assert_eq!(CHECK_INTERVAL, Duration::from_secs(2 * 60 * 60));
    let (mut app, _) = started(InstallCapability::Restart);
    fire_check(&mut app);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), "2026.1101.7"))),
    );
    let id = the_timer(&effects);
    assert_eq!(schedules(&effects)[0].1, CHECK_INTERVAL);
    assert_eq!(app.machine.update.next_check, Some(id));
    let effects = app.apply(CoreEvent::Timer(id));
    assert_eq!(commands(&effects).len(), 1, "{effects:?}");
    // A stale timer (one replaced since) checks nothing.
    let mut app2 = app.clone();
    let stale = app2.apply(CoreEvent::Timer(TimerId(u64::MAX)));
    assert!(commands(&stale).is_empty());
}

#[test]
fn background_failure_backs_off_and_stays_silent() {
    let (mut app, _) = started(InstallCapability::Restart);
    let mut delays = Vec::new();
    for _ in 0..6 {
        fire_check(&mut app);
        let effects = checked(
            &mut app,
            Channel::Nightly,
            Err(UpdateError::Feed("connection refused".to_owned())),
        );
        delays.push(schedules(&effects)[0].1);
        assert!(
            update_button(&app).is_none(),
            "background failures are silent"
        );
        assert!(
            !matches!(app.machine.update.status, UpdateStatus::Failed { .. }),
            "{:?}",
            app.machine.update.status
        );
    }
    let minutes: Vec<u64> = delays.iter().map(|d| d.as_secs() / 60).collect();
    assert_eq!(minutes, [15, 30, 60, 120, 120, 120]);
    // A success resets the backoff.
    fire_check(&mut app);
    let effects = checked(&mut app, Channel::Nightly, Ok(None));
    assert_eq!(schedules(&effects)[0].1, CHECK_INTERVAL);
    fire_check(&mut app);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Err(UpdateError::Feed("x".to_owned())),
    );
    assert_eq!(schedules(&effects)[0].1, Duration::from_secs(15 * 60));
}

#[test]
fn manual_check_reports_up_to_date() {
    let (mut app, _) = started(InstallCapability::Restart);
    let effects = act(&mut app, UpdateAction::CheckNow);
    assert!(matches!(
        commands(&effects).as_slice(),
        [UpdateCommand::Check {
            channel: Channel::Nightly
        }]
    ));
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Checking { manual: true }
    );
    assert_eq!(
        update_settings(&app).status_line.as_deref(),
        Some("Checking for updates…")
    );
    assert!(!update_settings(&app).check_enabled);
    checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), "2026.1101.7"))),
    );
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::UpToDate { .. }
    ));
    assert_eq!(
        update_settings(&app).status_line.as_deref(),
        Some("You're up to date — 2026.1101.7")
    );
    assert!(update_settings(&app).check_enabled);
}

#[test]
fn manual_check_reports_failure() {
    let (mut app, _) = started(InstallCapability::Restart);
    act(&mut app, UpdateAction::CheckNow);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Err(UpdateError::Feed("timed out".to_owned())),
    );
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Failed {
            during: UpdatePhase::Check,
            user_started: true,
            ..
        }
    ));
    assert_eq!(
        update_settings(&app).status_line.as_deref(),
        Some("Couldn't check for updates")
    );
    // A manual check never backs off.
    assert_eq!(schedules(&effects)[0].1, CHECK_INTERVAL);
}

// --- what a check finds ---------------------------------------------------------------------

#[test]
fn newer_release_downloads_in_background_when_automatic() {
    let (app, effects) = offered(InstallCapability::Restart, true, nightly());
    match commands(&effects).as_slice() {
        [UpdateCommand::Download { release, to }] => {
            assert_eq!(*to, DownloadTo::Staging);
            assert_eq!(release.version, v("2026.1113.412"));
            assert_eq!(release.asset.kind, AssetKind::AppImage);
            assert_eq!(release.channel, Channel::Nightly);
        }
        other => panic!("expected a download, got {other:?}"),
    }
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Downloading {
            user_started: false,
            ..
        }
    ));
    assert!(update_button(&app).is_none(), "no button until Ready");
}

#[test]
fn newer_release_is_available_when_not_automatic() {
    let (app, effects) = offered(InstallCapability::Restart, false, nightly());
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Available {
            install: InstallCapability::Restart,
            ..
        }
    ));
    assert!(update_button(&app).is_some());
}

#[test]
fn same_or_older_version_is_up_to_date() {
    for version in ["2026.1101.7", "2026.1101.6", "2025.1231.900"] {
        let (app, effects) = offered(
            InstallCapability::Restart,
            true,
            with_version(nightly(), version),
        );
        assert!(commands(&effects).is_empty(), "{version}: {effects:?}");
        assert!(
            matches!(app.machine.update.status, UpdateStatus::UpToDate { .. }),
            "{version}: {:?}",
            app.machine.update.status
        );
    }
}

#[test]
fn matching_commit_is_up_to_date() {
    let mut manifest = nightly();
    manifest.commit = format!("{BUILD_COMMIT}deadbeefdeadbeefdeadbeefdead");
    let (app, effects) = offered(InstallCapability::Restart, true, manifest);
    assert!(commands(&effects).is_empty());
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::UpToDate { .. }
    ));
}

#[test]
fn feed_not_published_is_up_to_date_silently() {
    let (mut app, _) = started(InstallCapability::Restart);
    fire_check(&mut app);
    checked(&mut app, Channel::Nightly, Ok(None));
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::UpToDate { latest: None, .. }
    ));
    assert!(update_button(&app).is_none());
}

#[test]
fn below_minimum_version_is_manual() {
    let mut manifest = nightly();
    manifest.minimum_version = Some(v("2026.1105.1"));
    let (app, effects) = offered(InstallCapability::Restart, true, manifest);
    assert!(commands(&effects).is_empty(), "no background download");
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Available {
            install: InstallCapability::Manual(ManualReason::BelowMinimumVersion),
            ..
        }
    ));
}

#[test]
fn unknown_kind_is_manual() {
    let mut manifest = nightly();
    if let Some(asset) = manifest.assets.get_mut(&PlatformKey::LinuxX86_64) {
        asset.kind = AssetKind::Unknown("flatpak".to_owned());
    }
    let (app, effects) = offered(InstallCapability::Restart, true, manifest);
    assert!(commands(&effects).is_empty());
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Available {
            install: InstallCapability::Manual(ManualReason::UnknownKind),
            ..
        }
    ));
}

#[test]
fn read_only_install_is_manual() {
    let (mut app, effects) = offered(
        InstallCapability::Manual(ManualReason::ReadOnlyLocation),
        true,
        nightly(),
    );
    assert!(commands(&effects).is_empty(), "no background download");
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Available {
            install: InstallCapability::Manual(ManualReason::ReadOnlyLocation),
            ..
        }
    ));
    // The click downloads into Downloads, and the result is shown, never applied.
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(matches!(
        commands(&effects).as_slice(),
        [UpdateCommand::Download {
            to: DownloadTo::Downloads,
            ..
        }]
    ));
    let effects = downloaded(&mut app, "2026.1113.412");
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.machine
            .update
            .manual_result
            .as_ref()
            .map(|m| m.path_display.as_str()),
        Some("~/Downloads/Flaxative.AppImage")
    );
    let effects = act(&mut app, UpdateAction::RevealDownload);
    assert!(matches!(
        commands(&effects).as_slice(),
        [UpdateCommand::RevealDownload]
    ));
}

// --- the install location (#614) ------------------------------------------------------------

fn started_at(app: &mut App, version: Option<&str>, location: Option<&str>) {
    update(
        app,
        UpdateEvent::Started {
            build: build(version),
            install: InstallCapability::Restart,
            install_location: location.map(str::to_owned),
            now_ms: 1_000,
        },
    );
}

#[test]
fn install_location_reaches_the_settings_model() {
    let mut app = new_app();
    loaded(&mut app, settings());
    assert_eq!(
        update_settings(&app).install_location,
        None,
        "before Started"
    );
    started_at(
        &mut app,
        Some("2026.1101.7"),
        Some(r"C:\Users\ada\AppData\Local\Flaxative\current"),
    );
    let model = update_settings(&app);
    assert_eq!(
        model.install_location.as_deref(),
        Some(r"C:\Users\ada\AppData\Local\Flaxative\current")
    );
    assert_eq!(model.version_line, "Current version 2026.1101.7 (Nightly)");
}

#[test]
fn open_install_location_asks_the_runtime_even_in_a_development_build() {
    for version in [Some("2026.1101.7"), None] {
        let mut app = new_app();
        loaded(&mut app, settings());
        started_at(&mut app, version, Some("/home/ada/Applications"));
        let effects = act(&mut app, UpdateAction::OpenInstallLocation);
        assert_eq!(
            commands(&effects),
            vec![&UpdateCommand::OpenInstallLocation],
            "{version:?}"
        );
    }
}

#[test]
fn open_install_location_without_a_location_does_nothing() {
    let mut app = new_app();
    loaded(&mut app, settings());
    assert!(commands(&act(&mut app, UpdateAction::OpenInstallLocation)).is_empty());
    started_at(&mut app, Some("2026.1101.7"), None);
    assert!(commands(&act(&mut app, UpdateAction::OpenInstallLocation)).is_empty());
    assert_eq!(update_settings(&app).install_location, None);
}

// --- the button -----------------------------------------------------------------------------

#[test]
fn button_click_on_available_downloads_then_applies() {
    let (mut app, _) = offered(InstallCapability::Restart, false, nightly());
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(matches!(
        commands(&effects).as_slice(),
        [UpdateCommand::Download {
            to: DownloadTo::Staging,
            ..
        }]
    ));
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Downloading {
            user_started: true,
            ..
        }
    ));
    let effects = downloaded(&mut app, "2026.1113.412");
    // #740: the feed is checked once more before installing.
    assert_rechecks(&effects);
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Applying { relaunch: true }
    );
    let effects = checked(&mut app, Channel::Nightly, Ok(Some(nightly())));
    assert_installs(&app, &effects, true, "2026.1113.412");
}

#[test]
fn button_click_on_ready_applies_with_relaunch() {
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    let effects = downloaded(&mut app, "2026.1113.412");
    assert_eq!(
        commands(&effects),
        [&UpdateCommand::Keep {
            version: Some(v("2026.1113.412"))
        }],
        "a background download only stages"
    );
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert_rechecks(&effects);
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Applying { relaunch: true }
    );
    let effects = checked(&mut app, Channel::Nightly, Ok(Some(nightly())));
    assert_installs(&app, &effects, true, "2026.1113.412");
}

/// The effects are exactly the check of the nightly feed.
#[track_caller]
fn assert_rechecks(effects: &[Effect]) {
    let rest: Vec<&UpdateCommand> = commands(effects)
        .into_iter()
        .filter(|command| !matches!(command, UpdateCommand::Keep { .. }))
        .collect();
    assert!(
        matches!(
            rest.as_slice(),
            [UpdateCommand::Check {
                channel: Channel::Nightly
            }]
        ),
        "{effects:?}"
    );
}

/// The effects install exactly `version`, relaunching or not (a `Keep` of it may come first),
/// and nothing is downloaded or checked.
#[track_caller]
fn assert_installs(app: &App, effects: &[Effect], relaunch: bool, version: &str) {
    let rest: Vec<&UpdateCommand> = commands(effects)
        .into_iter()
        .filter(|command| !matches!(command, UpdateCommand::Keep { .. }))
        .collect();
    assert!(
        matches!(
            rest.as_slice(),
            [UpdateCommand::Apply { version: v_, relaunch: r }] if *r == relaunch && *v_ == v(version)
        ),
        "{effects:?}"
    );
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Applying { relaunch }
    );
    assert_eq!(
        app.machine.update.release().map(|release| release.version),
        Some(v(version)),
        "the release installed"
    );
}

/// The one download the effects ask for: its version and whether it goes to staging.
#[track_caller]
fn the_download(effects: &[Effect]) -> ReleaseVersion {
    match commands(effects).as_slice() {
        [
            UpdateCommand::Download {
                release,
                to: DownloadTo::Staging,
            },
        ] => release.version,
        other => panic!("expected one staging download, got {other:?}"),
    }
}

/// The `Keep` the effects send, if any.
fn kept(effects: &[Effect]) -> Option<Option<ReleaseVersion>> {
    commands(effects)
        .into_iter()
        .find_map(|command| match command {
            UpdateCommand::Keep { version } => Some(*version),
            _ => None,
        })
}

// --- always the newest release (#740, #744) ------------------------------------------------

/// A, the release first offered (the nightly fixture), and B, published after it.
const A: &str = "2026.1113.412";
const B: &str = "2026.1114.3";

/// Automatic updates, A downloaded in the background and verified: `Ready`.
fn ready_a() -> App {
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    let effects = downloaded(&mut app, A);
    assert_eq!(
        kept(&effects),
        Some(Some(v(A))),
        "the runtime is told to keep A"
    );
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
    assert_eq!(app.machine.update.staged().map(|r| r.version), Some(v(A)));
    app
}

/// A ready, B published and downloading in the background.
fn downloading_b() -> App {
    let mut app = ready_a();
    fire_check(&mut app);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert_eq!(the_download(&effects), v(B));
    app
}

#[test]
fn the_periodic_check_goes_on_while_an_update_is_ready() {
    let mut app = ready_a();
    let effects = fire_check(&mut app);
    assert_rechecks(&effects);
    // The button stays while the check runs.
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
    assert!(update_button(&app).is_some());
}

#[test]
fn a_newer_release_replaces_the_ready_update_in_the_background() {
    let mut app = downloading_b();
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Downloading { release, user_started: false, .. } if release.version == v(B)
    ));
    // A stays installable while B downloads: the button is still there.
    assert_eq!(app.machine.update.staged().map(|r| r.version), Some(v(A)));
    assert_eq!(
        button(&app),
        Some((UpdateIcon::Download, "Update available".to_owned(), true))
    );
    let effects = downloaded(&mut app, B);
    // Both sides agree on B before A is removed; nothing else happens.
    assert_eq!(
        commands(&effects),
        [&UpdateCommand::Keep {
            version: Some(v(B))
        }]
    );
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Ready { release, .. } if release.version == v(B)
    ));
    assert_eq!(app.machine.update.staged().map(|r| r.version), Some(v(B)));
}

#[test]
fn a_failed_background_replacement_keeps_the_ready_update() {
    let mut app = downloading_b();
    let effects = update(
        &mut app,
        UpdateEvent::Downloaded(Err(UpdateError::Download("offline".to_owned()))),
    );
    assert!(kept(&effects).is_none(), "nothing is removed");
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Ready { release, .. } if release.version == v(A)
    ));
    assert!(update_button(&app).is_some());
}

#[test]
fn apply_with_a_newer_release_published_downloads_and_installs_it() {
    let mut app = ready_a();
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert_rechecks(&effects);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert_eq!(the_download(&effects), v(B));
    // The button shows the download's progress and can stop it.
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Downloading { release, user_started: true, .. } if release.version == v(B)
    ));
    assert_eq!(
        button(&app).map(|b| (b.0, b.2)),
        Some((UpdateIcon::Spinning, true))
    );
    let effects = downloaded(&mut app, B);
    assert_eq!(kept(&effects), Some(Some(v(B))));
    assert_installs(&app, &effects, true, B);
}

#[test]
fn the_user_can_stop_the_newer_download_and_install_the_ready_update() {
    // #744 m2.
    let mut app = ready_a();
    act(&mut app, UpdateAction::ButtonClicked);
    checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert!(app.machine.update.can_skip_download());
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(
        matches!(
            commands(&effects).as_slice(),
            [UpdateCommand::CancelDownload, UpdateCommand::Apply { version, relaunch: true }]
                if *version == v(A)
        ),
        "{effects:?}"
    );
    // The stopped download's end, should it come, changes nothing.
    let effects = downloaded(&mut app, B);
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.machine.update.release().map(|r| r.version), Some(v(A)));
}

#[test]
fn apply_installs_the_ready_update_when_the_check_fails() {
    let mut app = ready_a();
    act(&mut app, UpdateAction::ButtonClicked);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Err(UpdateError::Feed("timed out".to_owned())),
    );
    assert_installs(&app, &effects, true, A);
}

#[test]
fn apply_installs_the_ready_update_when_the_newer_download_fails() {
    for error in [
        UpdateError::Download("offline".to_owned()),
        UpdateError::Verify,
    ] {
        let mut app = ready_a();
        act(&mut app, UpdateAction::ButtonClicked);
        checked(
            &mut app,
            Channel::Nightly,
            Ok(Some(with_version(nightly(), B))),
        );
        let effects = update(&mut app, UpdateEvent::Downloaded(Err(error.clone())));
        assert!(kept(&effects).is_none());
        assert_installs(&app, &effects, true, A);
    }
}

#[test]
fn an_older_manifest_never_replaces_the_ready_update() {
    // Older than A but newer than the running build, A itself, older than the build, none.
    for older in [Some("2026.1110.1"), Some(A), Some("2026.1001.1"), None] {
        let manifest = || older.map(|older| with_version(nightly(), older));
        let mut app = ready_a();
        fire_check(&mut app);
        let effects = checked(&mut app, Channel::Nightly, Ok(manifest()));
        assert!(commands(&effects).is_empty(), "{older:?}: {effects:?}");
        assert!(
            matches!(&app.machine.update.status, UpdateStatus::Ready { release, .. } if release.version == v(A)),
            "{older:?}: {:?}",
            app.machine.update.status
        );
        // Nor at install time: A is installed.
        act(&mut app, UpdateAction::ButtonClicked);
        let effects = checked(&mut app, Channel::Nightly, Ok(manifest()));
        assert_installs(&app, &effects, true, A);
    }
}

#[test]
fn a_running_download_is_never_replaced_and_the_newer_one_follows() {
    // A downloads in the background; nothing is ready yet. B appears meanwhile.
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    let effects = fire_check(&mut app);
    assert_rechecks(&effects);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert!(
        commands(&effects).is_empty(),
        "A is not cancelled: {effects:?}"
    );
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Downloading { release, .. } if release.version == v(A)
    ));
    // A ends: it is staged, then the feed is looked at again and B follows.
    let effects = downloaded(&mut app, A);
    assert_eq!(kept(&effects), Some(Some(v(A))));
    assert!(
        commands(&effects)
            .iter()
            .any(|command| matches!(command, UpdateCommand::Check { .. })),
        "{effects:?}"
    );
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert_eq!(the_download(&effects), v(B));
    downloaded(&mut app, B);
    assert_eq!(app.machine.update.staged().map(|r| r.version), Some(v(B)));
}

#[test]
fn not_newer_or_missing_manifests_while_a_newer_download_runs_change_nothing() {
    // #744 B2: A staged, B downloading; the feed answers A, something older, or nothing.
    for answer in [Some(A), Some("2026.1001.1"), None] {
        let mut app = downloading_b();
        fire_check(&mut app);
        let effects = checked(
            &mut app,
            Channel::Nightly,
            Ok(answer.map(|version| with_version(nightly(), version))),
        );
        assert!(commands(&effects).is_empty(), "{answer:?}: {effects:?}");
        assert!(
            matches!(&app.machine.update.status, UpdateStatus::Downloading { release, .. } if release.version == v(B)),
            "{answer:?}: the download goes on"
        );
        assert_eq!(
            app.machine.update.staged().map(|r| r.version),
            Some(v(A)),
            "{answer:?}"
        );
    }
}

#[test]
fn a_release_withdrawn_while_it_downloads_is_never_installed() {
    // #744 B2: the feed goes back to A while B downloads; B finishes anyway.
    let mut app = downloading_b();
    fire_check(&mut app);
    checked(&mut app, Channel::Nightly, Ok(Some(nightly())));
    let effects = downloaded(&mut app, B);
    // The runtime keeps A and drops B.
    assert_eq!(
        commands(&effects),
        [&UpdateCommand::Keep {
            version: Some(v(A))
        }]
    );
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Ready { release, .. } if release.version == v(A)
    ));
    // Every install path installs A.
    let mut quit = app.clone();
    let effects = update(&mut quit, UpdateEvent::Quitting);
    assert_installs(&quit, &effects, false, A);
    act(&mut app, UpdateAction::ButtonClicked);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Err(UpdateError::Feed("offline".to_owned())),
    );
    assert_installs(&app, &effects, true, A);

    // A 404 meanwhile withdraws nothing: B is staged.
    let mut app = downloading_b();
    fire_check(&mut app);
    checked(&mut app, Channel::Nightly, Ok(None));
    downloaded(&mut app, B);
    assert_eq!(app.machine.update.staged().map(|r| r.version), Some(v(B)));
}

#[test]
fn clicking_while_a_newer_release_downloads_installs_it_once_verified() {
    let mut app = downloading_b();
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Downloading {
            user_started: true,
            ..
        }
    ));
    let effects = downloaded(&mut app, B);
    assert_installs(&app, &effects, true, B);

    // B fails: A is installed.
    let mut app = downloading_b();
    act(&mut app, UpdateAction::ButtonClicked);
    let effects = update(
        &mut app,
        UpdateEvent::Downloaded(Err(UpdateError::Download("offline".to_owned()))),
    );
    assert_installs(&app, &effects, true, A);
}

#[test]
fn quitting_installs_the_ready_update_without_checking_or_downloading() {
    // #744 B3: B is published, but quitting fetches nothing and installs A at once.
    let mut app = ready_a();
    let effects = update(&mut app, UpdateEvent::Quitting);
    assert_installs(&app, &effects, false, A);
    assert!(!app.machine.update.waiting_to_install());
}

#[test]
fn quitting_waits_only_for_a_newer_download_already_running() {
    // B finishes in time: B is installed.
    let mut app = downloading_b();
    let effects = update(&mut app, UpdateEvent::Quitting);
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert!(app.machine.update.waiting_to_install());
    let effects = downloaded(&mut app, B);
    assert_installs(&app, &effects, false, B);

    // B takes too long (or the user insists): its download stops and A is installed.
    let mut app = downloading_b();
    update(&mut app, UpdateEvent::Quitting);
    let effects = update(&mut app, UpdateEvent::QuitDeadline);
    assert!(
        matches!(
            commands(&effects).as_slice(),
            [
                UpdateCommand::CancelDownload,
                UpdateCommand::Apply { version, relaunch: false }
            ] if *version == v(A)
        ),
        "{effects:?}"
    );
    assert!(!app.machine.update.waiting_to_install());

    // Nothing waiting: the deadline does nothing.
    let mut app = ready_a();
    let effects = update(&mut app, UpdateEvent::QuitDeadline);
    assert!(commands(&effects).is_empty(), "{effects:?}");
}

#[test]
fn closing_the_window_during_the_buttons_recheck_installs_without_relaunch() {
    // #744 m1.
    let mut app = ready_a();
    act(&mut app, UpdateAction::ButtonClicked);
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Applying { relaunch: true }
    );
    let effects = update(&mut app, UpdateEvent::Quitting);
    assert_installs(&app, &effects, false, A);
    // Its late answer changes nothing.
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert!(commands(&effects).is_empty(), "{effects:?}");
    // The same with a newer download already running for the button.
    let mut app = downloading_b();
    act(&mut app, UpdateAction::ButtonClicked);
    update(&mut app, UpdateEvent::Quitting);
    let effects = downloaded(&mut app, B);
    assert_installs(&app, &effects, false, B);
}

#[test]
fn a_failed_manual_check_does_not_hide_the_ready_update() {
    // #744 m3.
    let mut app = ready_a();
    act(&mut app, UpdateAction::CheckNow);
    checked(
        &mut app,
        Channel::Nightly,
        Err(UpdateError::Feed("offline".to_owned())),
    );
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Failed { .. }
    ));
    // Quitting now still installs it.
    let mut quit = app.clone();
    let effects = update(&mut quit, UpdateEvent::Quitting);
    assert_installs(&quit, &effects, false, A);
    act(&mut app, UpdateAction::DismissError);
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Ready { release, .. } if release.version == v(A)
    ));
}

#[test]
fn a_newer_release_not_downloaded_in_the_background_keeps_the_ready_update_shown() {
    // #744 m4: automatic off (A was downloaded by an earlier click).
    let mut app = ready_a();
    act(&mut app, UpdateAction::SetAutomatic(false));
    fire_check(&mut app);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert!(matches!(
        &app.machine.update.status,
        UpdateStatus::Ready { release, .. } if release.version == v(A)
    ));
    // The button still fetches B first.
    act(&mut app, UpdateAction::ButtonClicked);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert_eq!(the_download(&effects), v(B));
}

#[test]
fn quitting_stops_a_download_it_does_not_wait_for() {
    // #744 W1: nothing staged (the first update downloading), automatic off, or a manual
    // download: the quit cancels it and installs nothing.
    let background = || offered(InstallCapability::Restart, true, nightly()).0;
    let clicked = || {
        let (mut app, _) = offered(InstallCapability::Restart, false, nightly());
        act(&mut app, UpdateAction::ButtonClicked);
        app
    };
    let manual = || {
        let (mut app, _) = offered(
            InstallCapability::Manual(ManualReason::ReadOnlyLocation),
            true,
            nightly(),
        );
        act(&mut app, UpdateAction::ButtonClicked);
        app
    };
    let newer_with_automatic_off = || {
        let mut app = downloading_b();
        act(&mut app, UpdateAction::SetAutomatic(false));
        app
    };
    for (name, mut app) in [
        ("background", background()),
        ("clicked", clicked()),
        ("manual", manual()),
        ("automatic off", newer_with_automatic_off()),
    ] {
        assert!(
            matches!(app.machine.update.status, UpdateStatus::Downloading { .. }),
            "{name}"
        );
        let effects = update(&mut app, UpdateEvent::Quitting);
        assert_eq!(
            commands(&effects),
            [&UpdateCommand::CancelDownload],
            "{name}"
        );
        assert!(!app.machine.update.waiting_to_install(), "{name}");
    }
    // A download the quit waits for is not stopped.
    let mut app = downloading_b();
    let effects = update(&mut app, UpdateEvent::Quitting);
    assert!(commands(&effects).is_empty(), "{effects:?}");
    assert!(app.machine.update.waiting_to_install());
}

#[test]
fn another_copy_updating_is_silent() {
    // #744 B3: the update lock is held by another process. A click keeps its button
    // ("Update available", clickable again) and shows no error (#744 m6).
    let (mut app, _) = offered(InstallCapability::Restart, false, nightly());
    act(&mut app, UpdateAction::ButtonClicked);
    update(&mut app, UpdateEvent::Downloaded(Err(UpdateError::Busy)));
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Available { .. }
    ));
    assert_eq!(
        button(&app),
        Some((UpdateIcon::Download, "Update available".to_owned(), true))
    );
    assert!(!app.machine.update.error_open);
    assert!(app.machine.update.failures_by_version.is_empty());
    // In the background it settles quietly.
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    update(&mut app, UpdateEvent::Downloaded(Err(UpdateError::Busy)));
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Idle { .. }
    ));
    assert!(update_button(&app).is_none());

    let mut app = ready_a();
    update(&mut app, UpdateEvent::Quitting);
    update(&mut app, UpdateEvent::ApplyFailed(UpdateError::Busy));
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
}

#[test]
fn a_blocked_newer_release_is_not_installed_in_place_of_the_ready_one() {
    let mut app = ready_a();
    std::sync::Arc::make_mut(&mut app.machine)
        .update
        .failures_by_version
        .insert(v(B), 3);
    act(&mut app, UpdateAction::ButtonClicked);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), B))),
    );
    assert_installs(&app, &effects, true, A);
}

#[test]
fn switching_channel_drops_the_ready_update_of_the_other_channel() {
    let mut app = ready_a();
    act(&mut app, UpdateAction::SetChannel(Channel::Stable));
    assert!(app.machine.update.staged().is_none());
    assert!(update_button(&app).is_none());
}

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event));
}

/// A logged-in app in a voice call in "Hangout", with an update `Ready`.
fn ready_in_a_call() -> App {
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    downloaded(&mut app, "2026.1113.412");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    }));
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": "amber-kestrel",
        }),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(
        flaxative_core::selectors::voice_status(&app).is_some_and(|status| status.connected),
        "the fixture call is connected"
    );
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
    app
}

#[test]
fn button_click_in_a_call_asks_first() {
    let mut app = ready_in_a_call();
    let effects = act(&mut app, UpdateAction::ButtonClicked);
    assert!(commands(&effects).is_empty(), "never applies in a call");
    assert!(app.machine.update.confirm_restart);
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
}

#[test]
fn confirm_restart_applies_and_cancel_keeps_ready() {
    let mut app = ready_in_a_call();
    act(&mut app, UpdateAction::ButtonClicked);
    let mut cancelled = app.clone();
    let effects = act(&mut cancelled, UpdateAction::CancelRestart);
    assert!(commands(&effects).is_empty());
    assert!(!cancelled.machine.update.confirm_restart);
    assert!(matches!(
        cancelled.machine.update.status,
        UpdateStatus::Ready { .. }
    ));

    let effects = act(&mut app, UpdateAction::ConfirmRestart);
    assert_rechecks(&effects);
    assert!(!app.machine.update.confirm_restart);
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Applying { relaunch: true }
    );
    let effects = checked(&mut app, Channel::Nightly, Ok(Some(nightly())));
    assert_installs(&app, &effects, true, "2026.1113.412");
}

#[test]
fn quitting_applies_without_relaunch_only_when_automatic() {
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    downloaded(&mut app, "2026.1113.412");
    let effects = update(&mut app, UpdateEvent::Quitting);
    // No check at quit (#744): the verified update is installed at once.
    assert_installs(&app, &effects, false, "2026.1113.412");
    assert!(!app.machine.update.waiting_to_install());

    // Automatic off: the user downloaded by clicking, then turned nothing on.
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    downloaded(&mut app, "2026.1113.412");
    act(&mut app, UpdateAction::SetAutomatic(false));
    let effects = update(&mut app, UpdateEvent::Quitting);
    assert!(commands(&effects).is_empty(), "{effects:?}");

    // Nothing ready: nothing to install, nothing fetched; the running download stops.
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    let effects = update(&mut app, UpdateEvent::Quitting);
    assert_eq!(commands(&effects), [&UpdateCommand::CancelDownload]);
}

#[test]
fn three_verify_failures_stop_background_downloads_of_that_version() {
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    for round in 0..3 {
        update(&mut app, UpdateEvent::Downloaded(Err(UpdateError::Verify)));
        assert!(
            update_button(&app).is_none(),
            "background failure is silent"
        );
        fire_check(&mut app);
        let effects = checked(&mut app, Channel::Nightly, Ok(Some(nightly())));
        let downloads = commands(&effects)
            .iter()
            .filter(|c| matches!(c, UpdateCommand::Download { .. }))
            .count();
        if round < 2 {
            assert_eq!(downloads, 1, "round {round}");
        } else {
            assert_eq!(downloads, 0, "the third failure stops it");
        }
    }
    assert_eq!(
        app.machine
            .update
            .failures_by_version
            .get(&v("2026.1113.412")),
        Some(&3)
    );
    // A newer version downloads again.
    fire_check(&mut app);
    let effects = checked(
        &mut app,
        Channel::Nightly,
        Ok(Some(with_version(nightly(), "2026.1114.1"))),
    );
    assert!(matches!(
        commands(&effects).as_slice(),
        [UpdateCommand::Download { .. }]
    ));
}

// --- channels and settings ------------------------------------------------------------------

#[test]
fn channel_change_rechecks_and_cancels_the_other_download() {
    let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Downloading { .. }
    ));
    let effects = act(&mut app, UpdateAction::SetChannel(Channel::Stable));
    let commands = commands(&effects);
    assert!(
        matches!(
            commands.as_slice(),
            [
                UpdateCommand::CancelDownload,
                UpdateCommand::Check {
                    channel: Channel::Stable
                }
            ]
        ),
        "{commands:?}"
    );
    assert_eq!(
        app.machine.update.settings_view.channel,
        Some(Channel::Stable)
    );
    // The late answer of the nightly feed changes nothing.
    let effects = checked(&mut app, Channel::Nightly, Ok(Some(nightly())));
    assert!(self::commands(&effects).is_empty());
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Checking { .. }
    ));
}

#[test]
fn switching_to_an_older_stable_offers_nothing() {
    let (mut app, _) = started(InstallCapability::Restart);
    act(&mut app, UpdateAction::SetChannel(Channel::Stable));
    let stable = with_version(manifest(STABLE, Channel::Stable), "2026.1020.3");
    let effects = checked(&mut app, Channel::Stable, Ok(Some(stable)));
    assert!(commands(&effects).is_empty());
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::UpToDate { .. }
    ));
    assert!(update_button(&app).is_none());
    let model = update_settings(&app);
    assert_eq!(model.channel, Channel::Stable);
    assert_eq!(model.stable_published, Some(true));
}

#[test]
fn settings_changes_are_persisted() {
    let (mut app, _) = started(InstallCapability::Restart);
    let effects = act(&mut app, UpdateAction::SetAutomatic(false));
    let saved = saved_settings(&effects).expect("saved");
    assert_eq!(
        saved.update,
        UpdateSettings {
            channel: None,
            automatic: false
        }
    );
    let effects = act(&mut app, UpdateAction::SetChannel(Channel::Stable));
    let saved = saved_settings(&effects).expect("saved");
    assert_eq!(saved.update.channel, Some(Channel::Stable));
    // Unchanged: nothing written.
    let effects = act(&mut app, UpdateAction::SetAutomatic(false));
    assert!(saved_settings(&effects).is_none());
    // The loaded settings come back on the next start.
    let mut again = new_app();
    let mut local = settings();
    local.update = UpdateSettings {
        channel: Some(Channel::Stable),
        automatic: false,
    };
    loaded(&mut again, local);
    assert_eq!(
        again.machine.update.settings_view.channel,
        Some(Channel::Stable)
    );
    assert!(!again.machine.update.settings_view.automatic);
}

// --- selectors ------------------------------------------------------------------------------

fn button(app: &App) -> Option<(UpdateIcon, String, bool)> {
    update_button(app).map(
        |UpdateButtonModel {
             icon,
             tooltip,
             enabled,
             ..
         }| (icon, tooltip, enabled),
    )
}

/// What the button shows: glyph, tooltip, enabled.
type Shown = (UpdateIcon, &'static str, bool);

#[test]
fn button_model_per_status() {
    let available = || offered(InstallCapability::Restart, false, nightly()).0;
    let user_downloading = || {
        let mut app = available();
        act(&mut app, UpdateAction::ButtonClicked);
        app
    };
    let ready = || {
        let (mut app, _) = offered(InstallCapability::Restart, true, nightly());
        downloaded(&mut app, "2026.1113.412");
        app
    };
    let applying = || {
        let mut app = ready();
        act(&mut app, UpdateAction::ButtonClicked);
        app
    };
    let failed_user = || {
        let mut app = user_downloading();
        update(
            &mut app,
            UpdateEvent::Downloaded(Err(UpdateError::Download("disk full".to_owned()))),
        );
        app
    };
    let dev = || {
        let mut app = new_app();
        started_with(&mut app, build(None), InstallCapability::Restart);
        app
    };
    let idle = || started(InstallCapability::Restart).0;
    let background_downloading = || offered(InstallCapability::Restart, true, nightly()).0;

    let table: Vec<(&str, App, Option<Shown>)> = vec![
        ("disabled", dev(), None),
        ("idle", idle(), None),
        ("background downloading", background_downloading(), None),
        (
            "available",
            available(),
            Some((UpdateIcon::Download, "Update available", true)),
        ),
        (
            "ready",
            ready(),
            Some((UpdateIcon::Download, "Update available", true)),
        ),
        (
            "user downloading",
            user_downloading(),
            Some((UpdateIcon::Spinning, "Updating… 0%", false)),
        ),
        (
            "applying",
            applying(),
            Some((UpdateIcon::Spinning, "Updating…", false)),
        ),
        (
            "failed (user)",
            failed_user(),
            Some((UpdateIcon::Error, "Update failed", true)),
        ),
    ];
    for (name, app, want) in table {
        let got = button(&app);
        let want = want.map(|(icon, tooltip, enabled)| (icon, tooltip.to_owned(), enabled));
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn progress_tooltip_shows_percent() {
    let (mut app, _) = offered(InstallCapability::Restart, false, nightly());
    act(&mut app, UpdateAction::ButtonClicked);
    update(
        &mut app,
        UpdateEvent::Progress {
            received: 42,
            total: 100,
        },
    );
    let model = update_button(&app).expect("a button");
    assert_eq!(model.tooltip, "Updating… 42%");
    assert_eq!(model.progress, Some(0.42));
    assert!(!model.enabled);
}

#[test]
fn settings_model_for_dev_build() {
    let mut app = new_app();
    loaded(&mut app, settings());
    started_with(&mut app, build(None), InstallCapability::Restart);
    let model = update_settings(&app);
    assert!(model.development_build);
    assert!(!model.check_enabled);
    assert_eq!(model.status_line, None);
    assert_eq!(model.channel, Channel::Nightly);
    assert!(model.automatic);
}

#[test]
fn stable_unpublished_disables_the_option() {
    let (mut app, _) = started(InstallCapability::Restart);
    assert_eq!(update_settings(&app).stable_published, None);
    act(&mut app, UpdateAction::SetChannel(Channel::Stable));
    checked(&mut app, Channel::Stable, Ok(None));
    let model = update_settings(&app);
    assert_eq!(model.stable_published, Some(false));
    assert_eq!(model.version_line, "Current version 2026.1101.7 (Nightly)");
}

#[test]
fn client_info_line_formats_channel_version_commit() {
    let mut app = new_app();
    let mut info = build(Some("2026.1113.412"));
    info.commit = "5817ae6c0d1e".to_owned();
    started_with(&mut app, info, InstallCapability::Restart);
    assert_eq!(
        client_info(&app, "Flaxative", "Linux (x86_64)"),
        "Nightly Flaxative 2026.1113.412 (5817ae6c0d1e)\nLinux (x86_64)"
    );
    let mut dev = new_app();
    started_with(&mut dev, build(None), InstallCapability::Restart);
    assert_eq!(
        client_info(&dev, "Flaxative", "Linux (x86_64)"),
        format!("Development Flaxative ({BUILD_COMMIT})\nLinux (x86_64)")
    );
}

#[test]
fn local_settings_without_update_table_default() {
    // The settings of a file without an `[update]` table: the defaults.
    let local = settings();
    assert_eq!(local.update, UpdateSettings::default());
    assert_eq!(
        UpdateSettings::default(),
        UpdateSettings {
            channel: None,
            automatic: true
        }
    );
    // Through the store: loaded, then written back unchanged by an unrelated change.
    let mut app = new_app();
    loaded(&mut app, local.clone());
    let effects = app.apply(CoreEvent::User(UserAction::SetNotificationsEnabled(false)));
    let saved = saved_settings(&effects).expect("saved");
    assert_eq!(saved.update, local.update);
    // The channel serialises as the proto's wire words, the table's values.
    assert_eq!(
        serde_json::to_value(Channel::Stable).expect("serialises"),
        json!("stable")
    );
}
