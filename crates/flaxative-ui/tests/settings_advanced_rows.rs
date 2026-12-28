//! The Advanced rows (Settings plan Task 20; spec §12, rows 70–74): "Developer mode" and
//! what it shows (the Developer group's two tabs, "Copy build info", "Copy device ID"),
//! "Keyboard hints" in the tooltips that carry a shortcut, and "Voice channel join behavior"
//! on the voice channel rows. The store is driven through `App::apply` with the fixtures.

use flaxative_core::settings::{PrefsChange, SettingsAction};
use flaxative_core::update::{BuildInfo, InstallCapability, UpdateEvent};
use flaxative_core::voice::VoiceEvent;
use flaxative_core::{App, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::screens::main::{
    self, Message, header, participant_menu, status_popout, user_area,
};
use flaxative_ui::screens::settings::{self, Outcome, Panel, advanced, advanced_chat, nav};
use flaxative_ui::widgets::tooltip;
use fluxer_proto::update::{Channel, PlatformKey};
use fluxer_proto::{GatewayEvent, Snowflake};
use serde_json::Value;

mod common;
use common::{ADA, CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};

/// The connection ids of `fixtures/gateway/voice_server_update.json` and of Ada.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";

fn developer_mode(app: &mut App, on: bool) {
    user(
        app,
        UserAction::Settings(flaxative_core::settings::developer_mode_change(on)),
    );
}

fn prefs(app: &mut App, change: PrefsChange) {
    user(
        app,
        UserAction::Settings(SettingsAction::WritePrefs(vec![change])),
    );
}

fn listed(app: &App) -> Vec<SettingsTab> {
    settings::model(app)
        .nav
        .iter()
        .flat_map(|group| group.items.iter().map(|item| item.tab))
        .collect()
}

#[test]
fn smooth_scrolling_control_is_searchable_and_writes_only_the_device() {
    use flaxative_core::selectors::settings_pages;
    use flaxative_core::{Effect, PersistOp};
    let mut app = common::app_with_history_in_zone(0, Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    assert!(settings_pages::accessibility_local(&app).smooth_scrolling);
    assert_eq!(
        advanced::accessibility_rows(&app),
        advanced::RowsSection::Accessibility {
            smooth_scrolling: true,
            writable: true,
        }
    );
    let index = settings::search::index(&app);
    assert!(
        index
            .iter()
            .any(|item| item.tab == SettingsTab::AdvancedSettings
                && item.section.as_deref() == Some(advanced::ACCESSIBILITY)
                && item.label == advanced::SMOOTH_SCROLLING)
    );
    for on in [false, true] {
        let before = app.user_settings.queue.settings().cloned();
        let Outcome::Action(action) = settings::update(
            settings::Message::AdvancedRows(advanced::RowMessage::SmoothScrolling(on)),
            &app,
        ) else {
            panic!("expected local settings action");
        };
        let effects = app.apply(CoreEvent::User(action));
        assert!(effects.iter().any(|effect| matches!(effect,
            Effect::Persist(PersistOp::SaveMachineSettings(saved))
                if saved.accessibility.smooth_scrolling == on)));
        assert!(!effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: flaxative_core::ApiRequest::WriteUserSettings { .. },
                ..
            }
        )));
        assert_eq!(app.user_settings.queue.settings().cloned(), before);
        assert_eq!(
            settings_pages::accessibility_local(&app).smooth_scrolling,
            on
        );
        assert!(settings_pages::accessibility_local(&app).sync_reduced_motion);
        assert!(!settings_pages::accessibility_local(&app).reduced_motion);
    }
}

#[test]
fn favorites_visibility_switch_requires_readable_account_preferences() {
    use fluxer_proto::prefs::SyncedPreferences;
    use fluxer_proto::UserSettings;
    let fresh = App::new(flaxative_core::CoreConfig::new(
        url::Url::parse("https://fluxer.example/").unwrap(),
    ));
    let turn_off = settings::Message::AdvancedRows(advanced::RowMessage::ShowFavorites(false));
    let rows = appearance(&fresh);
    assert!(rows.show_favorites && !rows.favorites_writable);
    assert!(matches!(settings::update(turn_off.clone(), &fresh), Outcome::None));
    let mut app = app_with_history(Vec::new());
    let hydrate = |app: &mut App, encoded: String| {
        app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
            UserSettings::from(serde_json::json!({"synced_preferences": encoded})),
        )));
    };
    hydrate(&mut app, "!not base64".to_owned());
    let rows = appearance(&app);
    assert!(rows.show_favorites && !rows.favorites_writable);
    assert!(matches!(settings::update(turn_off.clone(), &app), Outcome::None));
    let mut snapshot = SyncedPreferences::default();
    snapshot.accessibility.show_favorites = Some(true);
    hydrate(&mut app, snapshot.encode());
    let rows = appearance(&app);
    assert!(rows.show_favorites && rows.favorites_writable);
    assert!(settings::search::index(&app).iter().any(|item|
        item.tab == SettingsTab::AdvancedSettings && item.label == advanced::ENABLE_FAVORITES));
    assert!(matches!(
        settings::update(turn_off, &app),
        Outcome::Action(UserAction::Settings(SettingsAction::WritePrefs(changes)))
            if changes == vec![PrefsChange::ShowFavorites(false)]
    ));
}

#[test]
fn developer_tabs_listed_only_in_developer_mode() {
    let mut app = app_with_history(Vec::new());
    let tabs = listed(&app);
    assert!(!tabs.contains(&SettingsTab::EmbedDebugger));
    assert!(!tabs.contains(&SettingsTab::ComponentGallery));
    assert!(
        tabs.contains(&SettingsTab::Applications),
        "Applications stays"
    );
    developer_mode(&mut app, true);
    let tabs = listed(&app);
    assert!(tabs.contains(&SettingsTab::EmbedDebugger));
    assert!(tabs.contains(&SettingsTab::ComponentGallery));
    // The full list stays what the parity check compares.
    assert_eq!(
        nav::model(SettingsTab::AdvancedSettings),
        nav::model_for(SettingsTab::AdvancedSettings, true, true)
    );

    // The switch, in the Advanced tab's Developer section, writes the account's member.
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    let developer = settings::model(&app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::AdvancedRows(advanced::RowsSection::Developer { developer_mode }) => {
                Some(developer_mode)
            }
            _ => None,
        });
    assert_eq!(developer, Some(true));
    match settings::update(
        settings::Message::AdvancedRows(advanced::RowMessage::DeveloperMode(false)),
        &app,
    ) {
        Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        other => panic!("an action: {other:?}"),
    }
    assert!(!app.user_settings.developer_mode());
}

/// In #Hangout with Ada: joined, the server answered, the room is up.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    voice_update(&mut app, voice_state(ADA, ADAS));
    app
}

fn with_build(app: &mut App) {
    app.apply(CoreEvent::Update(UpdateEvent::Started {
        build: BuildInfo {
            version: None,
            channel: Channel::Nightly,
            commit: "0123456789ab".to_owned(),
            platform: Some(PlatformKey::LinuxX86_64),
        },
        install: InstallCapability::Restart,
        install_location: None,
        now_ms: 1_000,
    }));
}

fn popout(app: &mut App) -> status_popout::PopoutModel {
    user(app, UserAction::OpenStatusPopout);
    status_popout::model(app, &status_popout::State::default()).expect("the popout is open")
}

#[test]
fn copy_items_only_in_developer_mode() {
    let mut app = in_call();
    with_build(&mut app);
    assert!(!popout(&mut app).copy_build_info);
    assert!(
        !participant_menu::model(&app, Snowflake(ADA), Some(ADAS))
            .labels()
            .contains(&participant_menu::COPY_DEVICE_ID)
    );
    developer_mode(&mut app, true);
    assert!(popout(&mut app).copy_build_info);
    // "Copy build info" copies the tray's build line through the store.
    let mut state = status_popout::State::default();
    let actions = status_popout::update(&mut state, status_popout::Message::CopyBuildInfo, &app);
    let effects: Vec<_> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            flaxative_core::Effect::Clipboard(flaxative_core::chat::ClipboardWrite::Text(text))
                if text == "Nightly Desktop dev (0123456789ab)"
        )),
        "{effects:?}"
    );
    // "Copy device ID" opens the last group of the menu of one connection, with that
    // connection's id, before "Copy user ID"; not on the row of the user as a whole.
    let menu = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    assert_eq!(
        menu.groups.last().map(Vec::as_slice),
        Some(
            &[
                participant_menu::Entry::CopyDeviceId(ADAS.to_owned()),
                participant_menu::Entry::DebugUser,
                participant_menu::Entry::CopyUserId,
            ][..]
        )
    );
    assert!(
        !participant_menu::model(&app, Snowflake(ADA), None)
            .labels()
            .contains(&participant_menu::COPY_DEVICE_ID)
    );
    // The row closes the menu (the shell writes the clipboard).
    let mut open = Some(participant_menu::State {
        user_id: Snowflake(ADA),
        connection_id: Some(ADAS.to_owned()),
        position: iced::Point::ORIGIN,
        submenu: None,
        surface: participant_menu::Surface::List,
    });
    let actions = participant_menu::update(
        &mut open,
        participant_menu::Message::CopyDeviceId(ADAS.to_owned()),
        &app,
    );
    assert!(actions.is_empty() && open.is_none());
}

#[test]
fn copy_id_items_are_unconditional() {
    let mut app = app_with_history(Vec::new());
    for on in [false, true] {
        developer_mode(&mut app, on);
        assert_eq!(popout(&mut app).copy_user_id, status_popout::COPY_USER_ID);
        let menu = flaxative_core::menus::user::user(
            &app,
            flaxative_core::menus::user::UserMenuContext {
                user_id: Snowflake(ADA),
                guild_id: Some(GUILD),
                channel_id: None,
                message: None,
            },
        );
        assert!(
            menu.groups
                .iter()
                .flatten()
                .any(|item| item.label == "Copy user ID"),
            "developer mode {on}"
        );
    }
}

fn hangout_row(app: &App) -> main::ChannelItem {
    main::model(app)
        .sidebar
        .sections
        .iter()
        .flat_map(|section| section.channels.iter())
        .find(|channel| channel.id == HANGOUT)
        .cloned()
        .expect("#Hangout in the sidebar")
}

fn join() -> Message {
    Message::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    }
}

#[test]
fn double_click_required_when_set() {
    let mut app = app_with_history(Vec::new());
    // Off (the default): a click joins, a double click adds nothing.
    let row = hangout_row(&app);
    assert_eq!(row.on_press(), join());
    assert_eq!(row.on_double_press(), None);
    // On: a click opens the channel, a double click joins.
    prefs(
        &mut app,
        PrefsChange::VoiceChannelJoinRequiresDoubleClick(true),
    );
    let row = hangout_row(&app);
    assert_eq!(
        row.on_press(),
        Message::VoiceChannelAction {
            channel_id: HANGOUT,
            action: main::VoiceChannelAction::OpenChat
        }
    );
    assert_eq!(row.on_double_press(), Some(join()));
    // Once in the channel, neither joins again.
    let app = in_call();
    let row = hangout_row(&app);
    assert_eq!(row.on_press(), Message::SelectChannel(HANGOUT));
    assert_eq!(row.on_double_press(), None);
}

fn appearance(app: &App) -> advanced::AppearanceRows {
    match advanced::appearance_rows(app) {
        advanced::RowsSection::Appearance(rows) => rows,
        other => panic!("the Appearance section: {other:?}"),
    }
}

#[test]
fn confirm_before_joining_when_set_and_disabled_under_double_click() {
    let mut app = app_with_history(Vec::new());
    prefs(
        &mut app,
        PrefsChange::ConfirmBeforeJoiningVoiceChannels(true),
    );
    // A click asks first; its primary button joins, Cancel does not.
    let ask = Message::AskJoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    };
    assert_eq!(hangout_row(&app).on_press(), ask);
    let mut local = flaxative_ui::Local::default();
    assert!(main::update(&mut local, ask.clone(), &app).is_empty());
    assert_eq!(
        local.account.voice_join_confirm,
        Some((Some(GUILD), HANGOUT))
    );
    let cancel = main::message_actions::confirm::Message::Cancel;
    assert!(main::update(&mut local, Message::JoinVoiceConfirm(cancel), &app).is_empty());
    assert_eq!(local.account.voice_join_confirm, None);
    main::update(&mut local, ask, &app);
    let confirm = main::message_actions::confirm::Message::Confirm;
    let actions = main::update(&mut local, Message::JoinVoiceConfirm(confirm), &app);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::JoinVoice {
                guild_id: Some(GUILD),
                channel_id: HANGOUT,
            }]
        ),
        "{actions:?}"
    );
    let model = main::message_actions::confirm::join_voice();
    assert_eq!(
        (
            model.title.as_str(),
            model.body.as_str(),
            model.primary.as_str()
        ),
        (
            "Join voice channel",
            "Join this voice channel?",
            "Join voice channel"
        )
    );
    let rows = appearance(&app);
    assert!(rows.confirm_join && !rows.confirm_join_disabled);

    // Under "Require double-click", the switch reads off and is disabled, and the double
    // click joins without asking.
    prefs(
        &mut app,
        PrefsChange::VoiceChannelJoinRequiresDoubleClick(true),
    );
    let rows = appearance(&app);
    assert!(!rows.confirm_join && rows.confirm_join_disabled);
    assert_eq!(hangout_row(&app).on_double_press(), Some(join()));
}

#[test]
fn tooltips_drop_the_shortcut_when_hints_are_off() {
    let mut app = app_with_history(Vec::new());
    assert_eq!(
        tooltip::shown_keys(
            user_area::SETTINGS_KEYS,
            user_area::controls(&app).keyboard_hints
        ),
        Some(user_area::SETTINGS_KEYS)
    );
    assert_eq!(
        tooltip::shown_keys(header::PINS_KEYS, true),
        Some(header::PINS_KEYS)
    );
    assert!(appearance(&app).keyboard_hints);
    // "Keyboard hints" off writes `hide_keyboard_hints`.
    match settings::update(
        settings::Message::AdvancedRows(advanced::RowMessage::KeyboardHints(false)),
        &app,
    ) {
        Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        other => panic!("an action: {other:?}"),
    }
    assert!(flaxative_core::selectors::settings_pages::accessibility(&app).hide_keyboard_hints);
    assert!(!appearance(&app).keyboard_hints);
    assert_eq!(
        tooltip::shown_keys(
            user_area::SETTINGS_KEYS,
            user_area::controls(&app).keyboard_hints
        ),
        None
    );
    assert_eq!(tooltip::shown_keys(header::INBOX_KEYS, false), None);
    // A tooltip without a shortcut never shows one.
    assert_eq!(tooltip::shown_keys(&[], true), None);
}

/// The two chat rows sit at the end of Advanced → Chat, in the original's order, and write
/// their settings.
#[test]
fn chat_rows_write_their_settings() {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    let chat = advanced_chat::model(&app);
    let tail: Vec<_> = chat.rows.iter().rev().take(2).rev().collect();
    assert_eq!(
        tail,
        [
            &advanced_chat::Row::Setting {
                row: advanced_chat::SettingRow::SequentialFileSend,
                value: false,
            },
            &advanced_chat::Row::Setting {
                row: advanced_chat::SettingRow::HideBlockedMessages,
                value: false,
            },
        ]
    );
    let action = advanced_chat::update(advanced_chat::Message::Setting(
        advanced_chat::SettingRow::SequentialFileSend,
        true,
    ))
    .expect("an action");
    app.apply(CoreEvent::User(action));
    assert!(flaxative_core::selectors::settings_pages::accessibility(&app).sequential_file_send);
}

/// "Copy voice diagnostics" (#1226, `UserAreaPopout.tsx:619-631`): in developer mode only,
/// with "In a call" under it while connected; its press asks the store, which asks the
/// runtime for `--debug-info`'s text, and the runtime's answer is copied as it is.
#[test]
fn copy_voice_diagnostics_in_developer_mode() {
    let mut app = app_with_history(Vec::new());
    assert_eq!(popout(&mut app).copy_voice_diagnostics, None);
    developer_mode(&mut app, true);
    assert_eq!(popout(&mut app).copy_voice_diagnostics, Some(None));
    let mut state = status_popout::State::default();
    let actions = status_popout::update(
        &mut state,
        status_popout::Message::CopyVoiceDiagnostics,
        &app,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Settings(SettingsAction::CopyVoiceDiagnostics)]
        ),
        "{actions:?}"
    );
    let effects: Vec<_> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            flaxative_core::Effect::Settings(
                flaxative_core::settings::SettingsCommand::CollectDiagnostics
            )
        )),
        "{effects:?}"
    );
    let report = "flaxative 0.1.0 (git 0123456789ab)\nos: linux x86_64 (Example OS)\n";
    let effects = app.apply(CoreEvent::Api(
        flaxative_core::ApiResult::DiagnosticsCollected(Some(
            flaxative_core::settings::diagnostics::DiagnosticsText::new(report),
        )),
    ));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            flaxative_core::Effect::Clipboard(flaxative_core::chat::ClipboardWrite::Text(text))
                if text == report
        )),
        "{effects:?}"
    );
    assert_eq!(app.admin.toast.as_deref(), Some("Copied to clipboard"));

    // In a call: the hint.
    let mut app = in_call();
    developer_mode(&mut app, true);
    assert_eq!(
        popout(&mut app).copy_voice_diagnostics,
        Some(Some(status_popout::IN_A_CALL))
    );
    assert_eq!(status_popout::IN_A_CALL, "In a call");
    assert_eq!(
        status_popout::COPY_VOICE_DIAGNOSTICS,
        "Copy voice diagnostics"
    );
}

/// "Copy user ID" ends the participant menu in every mode, alone in its group outside
/// developer mode, on oneself too, and copies the participant's id through the store
/// (`VoiceParticipantMenuData.tsx:1357-1365`, #1243).
#[test]
fn the_participant_menu_copies_the_user_id() {
    let mut app = in_call();
    for connection in [Some(ADAS), None] {
        let menu = participant_menu::model(&app, Snowflake(ADA), connection);
        assert_eq!(
            menu.groups.last().map(Vec::as_slice),
            Some(&[participant_menu::Entry::CopyUserId][..])
        );
    }
    let me = app.session.user().map(|user| user.id).expect("signed in");
    assert!(
        participant_menu::model(&app, me, None)
            .labels()
            .contains(&participant_menu::COPY_USER_ID)
    );
    let mut open = Some(participant_menu::State {
        user_id: Snowflake(ADA),
        connection_id: Some(ADAS.to_owned()),
        position: iced::Point::ORIGIN,
        submenu: None,
        surface: participant_menu::Surface::List,
    });
    let actions = participant_menu::update(&mut open, participant_menu::Message::CopyUserId, &app);
    assert!(open.is_none());
    let effects: Vec<_> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            flaxative_core::Effect::Clipboard(flaxative_core::chat::ClipboardWrite::Text(text))
                if *text == ADA.to_string()
        )),
        "{effects:?}"
    );
}

/// The labels of `menu`'s rows that open a "Debug …" dialog.
fn debug_rows(menu: &flaxative_core::menus::MenuModel) -> Vec<String> {
    menu.groups
        .iter()
        .flatten()
        .filter(|item| item.label.starts_with("Debug "))
        .map(|item| item.label.clone())
        .collect()
}

/// The "Debug …" rows show in developer mode only, each before its menu's copy row as in
/// the original (`ChannelMenuData.tsx:578-607`, `CategoryMenuData.tsx:317-333`,
/// `GuildMenuData.tsx:468-494`, `DMMenuData.tsx:670-700`, `GuildMemberContextMenu.tsx:351-370`),
/// and the dialog shows the record as JSON until it is closed (#1243).
#[test]
fn debug_dialogs_only_in_developer_mode() {
    use flaxative_core::menus::{self, UserMenuContext};
    use flaxative_core::record_debug::{NO_DATA, RecordDebug, RecordKind};
    use flaxative_ui::screens::main::modals::record_debug;

    const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
    let mut app = app_with_history(Vec::new());
    let member = |app: &App| {
        menus::user::user(
            app,
            UserMenuContext {
                user_id: Snowflake(ADA),
                guild_id: Some(GUILD),
                channel_id: None,
                message: None,
            },
        )
    };
    let all = |app: &App| {
        [
            debug_rows(&menus::channel::channel(app, common::GENERAL)),
            debug_rows(&menus::channel::category(app, LOBBY)),
            debug_rows(&menus::guild::guild(app, GUILD)),
            debug_rows(&member(app)),
        ]
    };
    for rows in all(&app) {
        assert!(rows.is_empty(), "{rows:?}");
    }
    developer_mode(&mut app, true);
    assert_eq!(
        all(&app),
        [
            vec!["Debug channel".to_owned()],
            vec!["Debug channel".to_owned()],
            vec!["Debug community".to_owned()],
            vec!["Debug user".to_owned(), "Debug member".to_owned()],
        ]
    );
    // A DM: "Debug user" for its other user, then "Debug channel".
    assert_eq!(
        debug_rows(&menus::dm::dm(&app, common::DM_ADA)),
        ["Debug user", "Debug channel"]
    );
    // The row comes just before "Copy channel ID", in the same group.
    let channel = menus::channel::channel(&app, common::GENERAL);
    let group = channel
        .groups
        .iter()
        .find(|group| group.iter().any(|item| item.label == "Copy channel ID"))
        .expect("the copy group");
    assert_eq!(
        group
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["Debug channel", "Copy channel ID"]
    );
    // The member menu's last group: "Debug user", "Debug member", "Copy user ID".
    assert_eq!(
        member(&app).groups.last().map(|group| group
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>()),
        Some(vec!["Debug user", "Debug member", "Copy user ID"])
    );

    // The row opens the dialog: the community's record, by its title, as JSON.
    let row = menus::guild::guild(&app, GUILD)
        .groups
        .into_iter()
        .flatten()
        .find(|item| item.label == "Debug community")
        .expect("the row");
    let flaxative_core::menus::MenuItemKind::Action(action) = row.kind else {
        panic!("an action row");
    };
    user(&mut app, action);
    let dialog = record_debug::model(&app).expect("the dialog is open");
    assert_eq!(dialog.title, "Community debug");
    assert_eq!(dialog.label, "Community record");
    let value: Value = serde_json::from_str(&dialog.json).expect("JSON");
    assert_eq!(value["id"], Value::String(GUILD.0.to_string()));
    assert!(value["roles"].is_array());
    assert!(
        main::open_modals(&flaxative_ui::Local::default(), &app)
            .contains(&main::Modal::RecordDebug)
    );
    user(&mut app, record_debug::update(record_debug::Message::Close));
    assert_eq!(record_debug::model(&app), None);

    // A record the client no longer has says so.
    user(
        &mut app,
        UserAction::OpenRecordDebug(RecordDebug {
            kind: RecordKind::Channel,
            id: Snowflake(1),
        }),
    );
    assert_eq!(
        record_debug::model(&app).map(|dialog| dialog.json),
        Some(NO_DATA.to_owned())
    );
}
