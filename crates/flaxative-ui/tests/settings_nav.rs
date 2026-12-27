//! The settings screen's model and message handling, without a window: what the screen shows
//! is `settings::model(&App)`, what it emits is `settings::update(..)`. Also checks the
//! skeleton (`flaxative_core::settings_tabs`) against the parity list in `docs/parity/`.

use flaxative_core::MachineSettings;
use flaxative_core::settings_tabs::{SettingsGroup, TABS};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    SettingsTab, UserAction,
};
use flaxative_ui::screens::settings::{
    self, ExperimentalModel, Message, NotificationsModel, Outcome, Panel, advanced, companion_apps,
    placeholder,
};
use flaxative_ui::{Local, UiMessage};
use fluxer_proto::GatewayEvent;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PARITY_LIST: &str = include_str!("../../../docs/parity/settings.toml");

/// An app that has loaded its local settings (status API token `old-token`) and is logged
/// in as the fixture user of `READY` (charlie).
fn ready_app() -> App {
    ready_app_on(serde_json::from_str(WELL_KNOWN).expect("well_known fixture"))
}

/// [`ready_app`] on an instance whose discovery document is `well_known`.
fn ready_app_on(well_known: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "old-token".to_owned()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(well_known).expect("discovery document"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("typed dispatch");
    app.apply(CoreEvent::Gateway(ready));
    app
}

/// Runs a settings message through `update` and the store, and returns the store's effects.
fn act(app: &mut App, message: Message) -> Vec<Effect> {
    match settings::update(message, app) {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        other => panic!("expected an action, got {other:?}"),
    }
}

fn saved_settings(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

#[test]
fn settings_tabs_in_web_app_order() {
    let ids: Vec<&str> = TABS.iter().map(|tab| tab.id()).collect();
    assert_eq!(
        ids,
        [
            // Your account
            "my_profile",
            "account_security",
            // Multi-instance plan Task 22: after "Account" (spec §6.5).
            "accounts",
            "privacy_safety",
            "linked_accounts",
            "authorized_apps",
            "blocked_users",
            "devices",
            // Billing
            "plutonium",
            "gift_inventory",
            // App settings
            "appearance",
            "themes",
            "notifications",
            "chat_settings",
            "voice_video",
            "accessibility",
            "language",
            "keybinds",
            "desktop_settings",
            "advanced_settings",
            // Developer
            "applications",
            "embed_debugger",
            "component_gallery",
        ]
    );
    for tab in TABS {
        assert_eq!(SettingsTab::from_id(tab.id()), Some(tab));
    }
    assert_eq!(SettingsTab::from_id("no_such_tab"), None);

    let groups: Vec<(SettingsGroup, usize)> = [
        SettingsGroup::YourAccount,
        SettingsGroup::Billing,
        SettingsGroup::AppSettings,
        SettingsGroup::Developer,
    ]
    .into_iter()
    .map(|group| (group, TABS.iter().filter(|t| t.group() == group).count()))
    .collect();
    assert_eq!(
        groups,
        [
            (SettingsGroup::YourAccount, 8),
            (SettingsGroup::Billing, 2),
            (SettingsGroup::AppSettings, 10),
            (SettingsGroup::Developer, 3),
        ]
    );
    assert_eq!(SettingsGroup::YourAccount.label(), "Your account");
    assert_eq!(SettingsGroup::AppSettings.label(), "App settings");

    // The web app's own words for the tabs (its `SettingsConstants.tsx` descriptors).
    assert_eq!(SettingsTab::MyProfile.label(), "Profile");
    assert_eq!(SettingsTab::AccountSecurity.label(), "Account");
    assert_eq!(SettingsTab::Appearance.label(), "Appearance");
    assert_eq!(SettingsTab::ChatSettings.label(), "Chat");
    assert_eq!(SettingsTab::VoiceVideo.label(), "Voice & video");
    assert_eq!(SettingsTab::Keybinds.label(), "Shortcuts");
    assert_eq!(SettingsTab::ComponentGallery.label(), "Design system");
}

#[test]
fn nav_lists_every_tab_in_groups_and_marks_the_open_one() {
    let mut app = ready_app();
    assert_eq!(app.ui.settings, None);
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Notifications,
    ))));

    let model = settings::model(&app);
    assert_eq!(model.tab, SettingsTab::Notifications);
    assert_eq!(model.title, "Notifications");
    // The fixtures' instance is self-hosted without premium: no Billing group (Settings
    // spec §4.3).
    let labels: Vec<&str> = model.nav.iter().map(|group| group.label).collect();
    assert_eq!(labels, ["Your account", "App settings", "Developer"]);
    let tabs: Vec<SettingsTab> = model
        .nav
        .iter()
        .flat_map(|group| group.items.iter().map(|item| item.tab))
        .collect();
    // Out of developer mode the Developer group's "Embed debugger" and "Design system" are
    // not listed (Settings plan Task 20); `nav::model` keeps every tab.
    let listed: Vec<SettingsTab> = TABS
        .into_iter()
        .filter(|tab| {
            !settings::nav::developer_only(*tab) && !tab.premium_only() && tab.listed(&app)
        })
        .collect();
    assert_eq!(tabs, listed);
    let selected: Vec<SettingsTab> = model
        .nav
        .iter()
        .flat_map(|group| &group.items)
        .filter(|item| item.selected)
        .map(|item| item.tab)
        .collect();
    assert_eq!(selected, [SettingsTab::Notifications]);

    // Clicking a tab opens it; closing returns to the main screen.
    act(&mut app, Message::SelectTab(SettingsTab::Keybinds));
    assert_eq!(app.ui.settings, Some(SettingsTab::Keybinds));
    assert_eq!(settings::model(&app).tab, SettingsTab::Keybinds);
    act(&mut app, Message::Close);
    assert_eq!(app.ui.settings, None);
}

#[test]
fn unbuilt_tabs_and_sections_keep_their_owner_and_say_not_yet() {
    let mut app = ready_app();

    // A tab without sections: one placeholder for the whole tab (Authorized apps is built,
    // Settings plan Task 16). The design system is the parity remainder's (20, Settings
    // spec §4.2); the page says no number (spec §14).
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::ComponentGallery,
    ))));
    let model = settings::model(&app);
    assert_eq!(
        model.panels,
        [Panel::Placeholder {
            section: None,
            owner: 20
        }]
    );
    assert_eq!(placeholder::TEXT, "Not available in Aurora yet.");

    // Sections have their own owner: audio came with voice (Voice plan, Task 21), video
    // with screen share (Screen share plan, Task 28), the overlay's with the overlay
    // (Overlay plan, Task 11); then the rest of the tab.
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::VoiceVideo,
    ))));
    let panels = settings::model(&app).panels;
    assert!(matches!(panels[0], Panel::VoiceVideo(_)), "{panels:?}");
    assert!(matches!(panels[1], Panel::ScreenShare(_)), "{panels:?}");
    assert!(matches!(panels[2], Panel::Overlay(_)), "{panels:?}");
    assert_eq!(
        panels[3..],
        [Panel::Placeholder {
            section: None,
            owner: 2
        }]
    );

    // No tab is empty, whatever it is.
    for tab in TABS {
        app.apply(CoreEvent::User(UserAction::OpenSettings(Some(tab))));
        let model = settings::model(&app);
        assert_eq!(model.title, tab.label());
        assert!(!model.panels.is_empty(), "{tab:?}");
        // Drawing it must not panic either.
        let _ = settings::view(&app);
    }
}

#[test]
fn account_panel_shows_the_user_and_logs_out() {
    let mut app = ready_app();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::AccountSecurity,
    ))));
    let model = settings::model(&app);
    let Some(Panel::Account(account)) = model.panels.first() else {
        panic!(
            "the Account tab starts with the account panel: {:?}",
            model.panels
        );
    };
    // The fixtures' instance signs in by email: the address, for the masked row (Settings
    // plan, Task 15).
    assert!(!account.page.username_sign_in);
    assert_eq!(account.page.email.as_deref(), Some("charlie@example.com"));
    // The whole tab, in the order of its sections: Sign-in details (Task 15), Security (Task
    // 16), Blocked users, Danger zone (Task 15), and nothing left to come.
    let kinds: Vec<&str> = model
        .panels
        .iter()
        .map(|panel| match panel {
            Panel::Account(_) => "account",
            Panel::Security(_) => "security",
            Panel::BlockedUsers(_) => "blocked_users",
            Panel::DangerZone => "danger_zone",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds[..4],
        ["account", "security", "blocked_users", "danger_zone"],
        "{:?}",
        model.panels
    );
    assert!(
        !model.panels.iter().any(|panel| matches!(
            panel,
            Panel::Placeholder {
                section: Some(_),
                ..
            }
        )),
        "{:?}",
        model.panels
    );

    assert!(matches!(
        settings::update(Message::LogOut, &app),
        Outcome::Action(UserAction::Logout)
    ));
}

#[test]
fn appearance_starts_with_the_preview_and_the_themes_link() {
    let mut app = ready_app();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Appearance,
    ))));
    let model = settings::model(&app);
    assert_eq!(
        model.panels.first(),
        Some(&Panel::Appearance(
            settings::appearance::AppearancePanel::Theme
        ))
    );
    assert!(model.panels.iter().any(|panel| matches!(
        panel,
        Panel::Appearance(settings::appearance::AppearancePanel::Interface { .. })
    )));
    // Genuine missing sections remain visibly identified.
    assert!(model.panels.contains(&Panel::Placeholder {
        section: Some("Active now"),
        owner: 20
    }));
}

#[test]
fn notifications_toggle_is_stored_in_the_local_settings() {
    let mut app = ready_app();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Notifications,
    ))));
    let enabled = |app: &App| {
        settings::model(app)
            .panels
            .iter()
            .find_map(|panel| match panel {
                Panel::Notifications(NotificationsModel::General(general)) => {
                    Some(general.desktop_notifications.on)
                }
                _ => None,
            })
    };
    assert_eq!(enabled(&app), Some(true), "on by default");

    let effects = act(&mut app, Message::NotificationsToggled(false));
    assert_eq!(
        saved_settings(&effects).map(|settings| settings.notifications_enabled),
        Some(false)
    );
    assert_eq!(enabled(&app), Some(false));
}

#[test]
fn companion_apps_toggle_and_connection_url() {
    let mut app = ready_app();
    let model = companion_apps::model(&app).expect("settings are loaded");
    assert!(!model.enabled, "off by default");
    assert_eq!(model.url, "ws://127.0.0.1:21863/status?token=old-token");

    let effects = act(&mut app, Message::StatusApiToggled(true));
    assert_eq!(
        saved_settings(&effects).map(|settings| settings.status_api.enabled),
        Some(true)
    );
    assert!(companion_apps::model(&app).expect("loaded").enabled);

    // "Copy" hands the URL, token included, to the shell for the clipboard.
    match settings::update(Message::CopyStatusUrl, &app) {
        Outcome::Copy(text) => assert_eq!(text, "ws://127.0.0.1:21863/status?token=old-token"),
        other => panic!("expected a copy, got {other:?}"),
    }

    // The panel is the Desktop tab's "Companion apps" section, under "Desktop window"
    // (Desktop shell 38).
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::DesktopSettings,
    ))));
    let panels = settings::model(&app).panels;
    assert!(
        matches!(panels.get(1), Some(Panel::CompanionApps(_))),
        "{panels:?}"
    );
    assert!(panels.contains(&Panel::Placeholder {
        section: None,
        owner: 6
    }));
}

#[test]
fn companion_apps_regenerate_changes_token() {
    let mut app = ready_app();
    let before = companion_apps::model(&app).expect("settings are loaded");

    // The store has no randomness: it asks the runtime for a token...
    let effects = act(&mut app, Message::RegenerateStatusToken);
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Persist(PersistOp::RegenerateStatusToken)]
        ),
        "{effects:?}"
    );
    assert_eq!(
        companion_apps::model(&app).expect("loaded").url,
        before.url,
        "nothing changes until the runtime answers"
    );

    // ...and the runtime's answer replaces the old one and is written to the settings file.
    let effects = app.apply(CoreEvent::Persisted(PersistResult::StatusToken(
        SecretString::from("new-token"),
    )));
    assert_eq!(
        saved_settings(&effects).map(|settings| settings.status_api.token.as_str()),
        Some("new-token")
    );
    let after = companion_apps::model(&app).expect("loaded");
    assert_ne!(after.url, before.url);
    assert_eq!(after.url, "ws://127.0.0.1:21863/status?token=new-token");
}

#[test]
fn companion_apps_debug_output_hides_the_token() {
    let app = ready_app();
    let model = companion_apps::model(&app).expect("settings are loaded");
    let debug = format!("{model:?} {:?}", settings::model(&app));
    assert!(!debug.contains("old-token"), "{debug}");
    // A token with characters a URL cannot hold as they are is still one query value.
    assert_eq!(
        companion_apps::connection_url("a b&c"),
        "ws://127.0.0.1:21863/status?token=a+b%26c"
    );
}

#[test]
fn shell_shows_the_settings_over_the_main_screen() {
    let mut app = ready_app();
    let local = Local::default();
    // Closed: the main screen. Open: the settings. Both must draw.
    let _: flaxative_ui::Element<'_, UiMessage> = flaxative_ui::view(&app, &local);
    app.apply(CoreEvent::User(UserAction::OpenSettings(None)));
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    let _: flaxative_ui::Element<'_, UiMessage> = flaxative_ui::view(&app, &local);
}

/// The `key = "value"` lines of one `[[setting]]` block of the parity list. The file is
/// written by `cargo xtask extract-parity` in exactly this shape.
fn field<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key} = \"");
    block
        .lines()
        .find_map(|line| line.strip_prefix(prefix.as_str()))
        .and_then(|rest| rest.strip_suffix('"'))
}

/// Settings that Daily use (sub-project 8) built or now reads inside a section another
/// sub-project owns (Daily use spec §10): the list says owner 8, the skeleton keeps the
/// section's owner.
const MOVED_TO_DAILY_USE: [&str; 3] = [
    "chat-settings-hide-muted-channels",
    "chat-settings-trust-domains",
    "notifications-afk-timeout",
];

/// Settings of the Desktop tab that the Desktop shell (6) left for later (Desktop shell spec
/// §3 rows 25 and 94, §17), with the follow-up of Settings spec §4.2 that has them now: the
/// hardware acceleration switch the parity remainder (20, D27). The skeleton keeps the tab's
/// owner. (The native title bar, once theme files' (18, D14), is built: #1500, owner 6.)
const MOVED_FROM_THE_SHELL: [(&str, u8); 1] = [("advanced-hardware-acceleration", 20)];

/// Aurora's own settings that another sub-project added to a section the skeleton gives to
/// User settings (7), with that sub-project: "Show member name styles" in Accessibility →
/// Visual (member cosmetics plan Task 33, owner 21: member cosmetics, #1486), and "Show community
/// tags" under it (community tags, #1530, with the cosmetics). Also the original's settings a
/// follow-up built, once done, in a section the skeleton gives to User settings (7): "Profile
/// type" and "Community nickname" on the Profile tab (Community profiles, #1092, owner 20: the
/// parity remainder).
const ADDED_BY_LATER_SUB_PROJECTS: [(&str, u8); 4] = [
    ("accessibility-show-member-name-styles", 21),
    ("accessibility-show-community-tags", 21),
    ("profile-type", 20),
    ("profile-community-nickname", 20),
];

/// The follow-ups of User settings (Settings spec §4.2): 13 pop-out windows, 14 multiple
/// accounts, 15 voice messages, 16 read aloud, 17 interface language and spellcheck, 18
/// theme files and sharing, 19 keyboard, 20 the parity remainder.
const FOLLOW_UPS: std::ops::RangeInclusive<u8> = 13..=20;

#[test]
fn skeleton_covers_every_tab_and_section_of_the_parity_list() {
    let blocks: Vec<&str> = PARITY_LIST.split("[[setting]]").skip(1).collect();
    assert!(
        blocks.len() >= 117,
        "the parity list has {} settings",
        blocks.len()
    );
    for block in blocks {
        let id = field(block, "id").expect("id");
        let tab_id = field(block, "tab").unwrap_or_else(|| panic!("`{id}` has no tab"));
        let tab = SettingsTab::from_id(tab_id)
            .unwrap_or_else(|| panic!("`{id}`: tab `{tab_id}` is not in settings_tabs::TABS"));
        let owner: u8 = field(block, "owner")
            .and_then(|owner| owner.parse().ok())
            .unwrap_or_else(|| panic!("`{id}` has no numeric owner"));
        let section = field(block, "section");
        if let Some(section) = section {
            assert!(
                tab.sections().iter().any(|known| known.id == section),
                "`{id}`: section `{section}` of tab `{tab_id}` is not in the skeleton"
            );
        }
        if MOVED_TO_DAILY_USE.contains(&id) {
            assert_eq!(owner, 8, "`{id}` moved to Daily use (spec §10)");
            continue;
        }
        if let Some((_, added)) = ADDED_BY_LATER_SUB_PROJECTS
            .iter()
            .find(|(added, _)| *added == id)
        {
            assert_eq!(owner, *added, "`{id}` is built by {added}");
            continue;
        }
        if let Some((_, moved)) = MOVED_FROM_THE_SHELL.iter().find(|(moved, _)| *moved == id) {
            assert_eq!(
                owner, *moved,
                "`{id}` moved to {moved} (Settings spec §4.2)"
            );
            continue;
        }
        // A section User settings (7) or an earlier sub-project built in part keeps its
        // owner; what it left is `planned` for a follow-up (Settings plan Task 23). A section
        // that is a follow-up's as a whole names it, and its settings agree.
        let skeleton = tab.owner_of(section);
        let status = field(block, "status").unwrap_or_default();
        if status == "planned" && FOLLOW_UPS.contains(&owner) && !FOLLOW_UPS.contains(&skeleton) {
            continue;
        }
        assert_eq!(
            skeleton, owner,
            "`{id}`: the skeleton and the parity list disagree on who builds \
             {tab_id}/{section:?}"
        );
    }
}

#[test]
fn advanced_tab_offers_experimental_e2ee_off_by_default() {
    let mut app = ready_app();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::AdvancedSettings,
    ))));
    let panels = settings::model(&app).panels;
    assert_eq!(
        panels[0],
        Panel::Experimental(ExperimentalModel {
            e2ee: false,
            location_tabs: false
        })
    );
    // Then Appearance (Settings plan Task 20), the screen-share settings of Advanced → Media
    // (Screen share plan, Task 28), the chat settings of Advanced → Chat (Text chat plan,
    // Task 33), Developer (Settings plan Task 20), Updates (Text chat plan, Task 73) and the
    // rest of the tab.
    assert!(
        matches!(
            panels[1],
            Panel::AdvancedRows(advanced::RowsSection::Appearance(_))
        ),
        "{panels:?}"
    );
    assert!(
        matches!(
            panels[2],
            Panel::AdvancedRows(advanced::RowsSection::Accessibility { .. })
        ),
        "{panels:?}"
    );
    assert!(matches!(panels[3], Panel::AdvancedMedia(_)), "{panels:?}");
    assert!(matches!(panels[4], Panel::AdvancedChat(_)), "{panels:?}");
    assert!(
        matches!(
            panels[5],
            Panel::AdvancedRows(advanced::RowsSection::Developer { .. })
        ),
        "{panels:?}"
    );
    assert!(matches!(panels[6], Panel::Updates(_)), "{panels:?}");
    assert_eq!(
        panels[7..],
        [Panel::Placeholder {
            section: None,
            owner: 7
        }]
    );
    assert_eq!(advanced::EXPERIMENTAL, "Experimental");

    // The switch is a voice setting, saved locally, and identifies to the gateway again.
    let effects = act(&mut app, Message::ExperimentalE2eeToggled(true));
    assert!(app.machine.voice.settings.experimental_e2ee);
    assert!(
        saved_settings(&effects).is_some_and(|saved| saved.voice_settings.experimental_e2ee),
        "{effects:?}"
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::ConnectGateway {
                e2ee_capable: true,
                ..
            }
        )),
        "{effects:?}"
    );
    assert_eq!(
        settings::model(&app).panels[0],
        Panel::Experimental(ExperimentalModel {
            e2ee: true,
            location_tabs: false
        })
    );
}

/// An app as [`ready_app`], discovered with `features` in place of the fixture's.
fn app_with_features(features: Value) -> App {
    let mut well_known: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    well_known["features"] = features;
    ready_app_on(well_known)
}

fn nav_labels(app: &App) -> Vec<&'static str> {
    settings::model(app)
        .nav
        .iter()
        .map(|group| group.label)
        .collect()
}

fn nav_tabs(app: &App) -> Vec<SettingsTab> {
    settings::model(app)
        .nav
        .iter()
        .flat_map(|group| group.items.iter().map(|item| item.tab))
        .collect()
}

/// The recorded instance is self-hosted and says nothing of premium (`well_known.json`):
/// `shouldShowPremiumFeatures` is false, so the Billing group and its heading are not listed
/// (Settings spec §4.3, `PremiumUtils.ts:21-26`). The tabs still open when asked for.
#[test]
fn billing_tabs_hidden_when_the_instance_says_so() {
    let mut app = ready_app();
    assert!(!app.session.premium_features);
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::Appearance,
    ))));
    assert!(!nav_labels(&app).contains(&SettingsGroup::Billing.label()));
    let tabs = nav_tabs(&app);
    assert!(!tabs.contains(&SettingsTab::Plutonium), "{tabs:?}");
    assert!(!tabs.contains(&SettingsTab::GiftInventory), "{tabs:?}");
    assert!(tabs.contains(&SettingsTab::Themes), "{tabs:?}");
    for tab in [SettingsTab::Plutonium, SettingsTab::GiftInventory] {
        assert!(tab.premium_only());
        assert!(!tab.listed(&app));
        assert!(!tab.listed_with(false, true));
    }

    // `premium_enabled: false` on a self-hosted instance says the same.
    let app = app_with_features(serde_json::json!({
        "self_hosted": true,
        "premium_enabled": false,
    }));
    assert!(!SettingsTab::Plutonium.listed(&app));
    assert_eq!(
        nav_labels(&app),
        ["Your account", "App settings", "Developer"]
    );
}

/// An instance that enables premium, or one that is not self-hosted, lists the Billing group
/// with its two tabs, after "Your account" (the web app's order); they stay placeholders
/// owned by the parity remainder (20).
#[test]
fn billing_tabs_listed_when_premium_is_enabled() {
    for features in [
        serde_json::json!({ "self_hosted": true, "premium_enabled": true }),
        serde_json::json!({ "self_hosted": false }),
    ] {
        let mut app = app_with_features(features.clone());
        assert!(app.session.premium_features, "{features}");
        assert_eq!(
            nav_labels(&app),
            ["Your account", "Billing", "App settings", "Developer"],
            "{features}"
        );
        let tabs = nav_tabs(&app);
        let billing: Vec<SettingsTab> = settings::model(&app)
            .nav
            .iter()
            .find(|group| group.label == SettingsGroup::Billing.label())
            .map(|group| group.items.iter().map(|item| item.tab).collect())
            .unwrap_or_default();
        assert_eq!(
            billing,
            [SettingsTab::Plutonium, SettingsTab::GiftInventory]
        );
        assert!(tabs.contains(&SettingsTab::Plutonium));
        app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
            SettingsTab::Plutonium,
        ))));
        assert_eq!(
            settings::model(&app).panels,
            [Panel::Placeholder {
                section: None,
                owner: 20
            }]
        );
    }
}
