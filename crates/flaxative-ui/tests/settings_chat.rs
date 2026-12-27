//! Settings → Chat and Advanced → Chat (Text chat plan, Task 33; spec §3.8, §9.10, §11):
//! the Display and Input sections bound to the account's synced settings and the local chat
//! settings, the Advanced tab's chat rows and their switch dialogs, and the parity entries of
//! spec §11. The store is driven through `App::apply` with the fixtures.

use flaxative_core::chat::settings::{ChatSettingChange, DisplaySettings};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp,
    PersistResult, SettingsTab, UserAction,
};
use flaxative_ui::screens::settings::advanced_chat::{self, Group, Row};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, State, chat};
use fluxer_proto::GatewayEvent;
use fluxer_proto::models::RenderSpoilers;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PARITY_LIST: &str = include_str!("../../../docs/parity/settings.toml");

/// Logged in as charlie with the local settings loaded, the settings open on `tab`.
fn app_on(tab: SettingsTab) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("typed dispatch");
    app.apply(CoreEvent::Gateway(ready));
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(tab))));
    app
}

/// Runs a settings message through the screen's state, `update` and the store; returns the
/// store's effects.
fn act(app: &mut App, state: &mut State, message: Message) -> Vec<Effect> {
    settings::apply_local(state, &message);
    match settings::update(message, app) {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        Outcome::None => Vec::new(),
        other => panic!("expected an action, got {other:?}"),
    }
}

fn display(app: &App) -> DisplaySettings {
    settings::model(app)
        .panels
        .iter()
        .find_map(|panel| match panel {
            Panel::ChatDisplay(display) => Some(*display),
            _ => None,
        })
        .expect("the Display section")
}

fn advanced(app: &App) -> advanced_chat::AdvancedChatModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::AdvancedChat(model) => Some(*model),
            _ => None,
        })
        .expect("the Advanced tab's Chat section")
}

/// The value of the row switch labelled `label`.
fn row_value(model: &advanced_chat::AdvancedChatModel, label: &str) -> bool {
    model
        .rows
        .iter()
        .find_map(|row| match row {
            Row::Switch { switch, .. } if switch.label == label => Some(switch.value),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no row `{label}`"))
}

fn patches(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::PatchUserSettings(_),
                    ..
                }
            )
        })
        .count()
}

fn saved(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Persist(PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_))
        )
    })
}

#[test]
fn chat_settings_bind() {
    let mut app = app_on(SettingsTab::ChatSettings);
    let mut state = State::default();

    // The tab is its two sections, nothing "coming later".
    let model = settings::model(&app);
    assert_eq!(model.title, "Chat");
    assert_eq!(
        model.panels,
        [
            Panel::ChatDisplay(DisplaySettings::default()),
            Panel::ChatInput(false)
        ]
    );
    assert_eq!(
        chat::SPOILER_OPTIONS.map(|(_, name, _)| name),
        ["On click", "In channels I moderate", "Always"]
    );

    // Display: synced settings, written to the account and shown at once.
    let effects = act(
        &mut app,
        &mut state,
        Message::Chat(ChatSettingChange::RenderEmbeds(false)),
    );
    assert_eq!(patches(&effects), 1, "{effects:?}");
    assert!(!display(&app).render_embeds);
    let effects = act(
        &mut app,
        &mut state,
        Message::Chat(ChatSettingChange::RenderSpoilers(RenderSpoilers::Always)),
    );
    assert_eq!(patches(&effects), 1, "{effects:?}");
    assert_eq!(display(&app).render_spoilers, RenderSpoilers::Always);
    act(
        &mut app,
        &mut state,
        Message::Chat(ChatSettingChange::InlineAttachmentMedia(false)),
    );
    assert!(!display(&app).inline_attachment_media);

    // Input: a local setting, saved.
    let effects = act(
        &mut app,
        &mut state,
        Message::Chat(ChatSettingChange::ConvertEmoticons(true)),
    );
    assert!(saved(&effects), "{effects:?}");
    assert!(app.chat.settings.convert_emoticons);
    assert!(
        settings::model(&app)
            .panels
            .contains(&Panel::ChatInput(true))
    );

    // Advanced: Experimental, Appearance (Settings plan Task 20), Media, then Chat, then the
    // rest of the tab.
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::AdvancedSettings,
    ))));
    let panels = settings::model(&app).panels;
    assert!(matches!(panels[4], Panel::AdvancedChat(_)), "{panels:?}");
    let model = advanced(&app);
    let configure: Vec<Group> = model
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Configure(group) => Some(*group),
            Row::Switch { .. } | Row::Setting { .. } => None,
        })
        .collect();
    assert_eq!(
        configure,
        [
            Group::MediaButtons,
            Group::MessageActionBar,
            Group::ExpressionAutocomplete,
            Group::InputButtons
        ]
    );
    assert!(row_value(&model, "Scroll to bottom when sending a message"));
    assert!(row_value(&model, "Turn text smileys into emoji"));
    assert!(!row_value(&model, "Strip tracking parameters from URLs"));

    // A row's switch.
    let effects = act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Set(
            ChatSettingChange::ScrollToBottomOnSend(false),
        )),
    );
    assert!(saved(&effects));
    assert!(!row_value(
        &advanced(&app),
        "Scroll to bottom when sending a message"
    ));
    let effects = act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Set(
            ChatSettingChange::SanitizeUrls(true),
        )),
    );
    // A synced preference: the settings queue writes it (#1212).
    assert_eq!(patches(&effects), 0, "{effects:?}");
    assert_eq!(
        effects
            .iter()
            .filter(|effect| matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::WriteUserSettings { .. },
                    ..
                }
            ))
            .count(),
        1,
        "a synced preference: {effects:?}"
    );
    assert!(row_value(
        &advanced(&app),
        "Strip tracking parameters from URLs"
    ));

    // "Configure" opens the group's dialog; its switches are the composer's buttons.
    act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Open(Group::InputButtons)),
    );
    assert_eq!(state.chat_group, Some(Group::InputButtons));
    let labels: Vec<&str> = advanced(&app)
        .group(Group::InputButtons)
        .iter()
        .map(|switch| switch.label)
        .collect();
    assert_eq!(
        labels,
        [
            "Show GIFs button",
            "Show media button",
            "Show stickers button",
            "Show emoji button",
            "Show send button"
        ]
    );
    act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Set(
            ChatSettingChange::ShowGifButton(false),
        )),
    );
    assert!(!app.chat.settings.show_gif_button);
    assert!(!advanced(&app).group(Group::InputButtons)[0].value);
    let _ = settings::view_with(&app, &state);
    act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Close),
    );
    assert_eq!(state.chat_group, None);

    // The action bar's switches depend on the first one.
    let bar = |app: &App| advanced(app).message_action_bar.clone();
    assert!(bar(&app).iter().all(|switch| !switch.disabled));
    act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Set(
            ChatSettingChange::ShowMessageActionBarOnlyMore(true),
        )),
    );
    let disabled: Vec<bool> = bar(&app).iter().map(|switch| switch.disabled).collect();
    assert_eq!(disabled, [false, false, true, true]);
    act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Set(
            ChatSettingChange::ShowMessageActionBar(false),
        )),
    );
    let disabled: Vec<bool> = bar(&app).iter().map(|switch| switch.disabled).collect();
    assert_eq!(disabled, [false, true, true, true]);

    // Leaving the tab closes a dialog.
    act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Open(Group::MediaButtons)),
    );
    act(
        &mut app,
        &mut state,
        Message::SelectTab(SettingsTab::ChatSettings),
    );
    assert_eq!(state, State::default());
}

// ---------------------------------------------------------------------------------------
// Daily use 37c: "Trust all external links" and the synced "Hide muted channels by default"

/// The trusted domains each `PATCH /users/@me/settings` among `effects` writes.
fn trusted_domain_writes(effects: &[Effect]) -> Vec<Vec<String>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::PatchUserSettings(patch),
                ..
            } => patch.trusted_domains.clone(),
            _ => None,
        })
        .collect()
}

/// The row switch labelled `label`.
fn row_switch(model: &advanced_chat::AdvancedChatModel, label: &str) -> advanced_chat::Switch {
    model
        .rows
        .iter()
        .find_map(|row| match row {
            Row::Switch { switch, .. } if switch.label == label => Some(*switch),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no row `{label}`"))
}

/// "Trust all external links" (`TrustAllExternalLinksControl`, `ChatSettingsTabLinksTab.tsx:33-95`):
/// after "Strip tracking parameters from URLs" as in `ChatSettingsIndex.ts`, on when the
/// account's trusted domains hold `*`; turning it on or off asks first, and the answer
/// writes `["*"]` or nothing at all.
#[test]
fn trust_all_switch_binds() {
    const LABEL: &str = "Trust all external links";
    let mut app = app_on(SettingsTab::AdvancedSettings);
    let mut state = State::default();

    let model = advanced(&app);
    let labels: Vec<&str> = model
        .rows
        .iter()
        .filter_map(|row| match row {
            Row::Switch { switch, .. } => Some(switch.label),
            Row::Configure(_) | Row::Setting { .. } => None,
        })
        .collect();
    let strip = labels
        .iter()
        .position(|label| *label == "Strip tracking parameters from URLs")
        .expect("the strip row");
    assert_eq!(labels[strip + 1], LABEL);
    let description = model.rows.iter().find_map(|row| match row {
        Row::Switch {
            switch,
            description,
        } if switch.label == LABEL => Some(*description),
        _ => None,
    });
    assert_eq!(
        description,
        Some("Skip the external link warning for all domains")
    );
    assert!(!row_value(&model, LABEL));

    // Turning it on asks first; nothing is written yet.
    let on = advanced_chat::toggled(&row_switch(&model, LABEL), true);
    assert_eq!(
        on,
        advanced_chat::Message::Ask(advanced_chat::Confirm::TrustAllLinks(true))
    );
    let effects = act(&mut app, &mut state, Message::AdvancedChat(on.clone()));
    assert!(trusted_domain_writes(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        state.chat_confirm,
        Some(advanced_chat::Confirm::TrustAllLinks(true))
    );
    assert!(!row_value(&advanced(&app), LABEL));
    let confirm = advanced_chat::Confirm::TrustAllLinks(true).model();
    assert_eq!(confirm.title, "Trust all external links?");
    assert_eq!(
        confirm.body,
        "This will trust all external links and skip the warning for every domain. Your \
         existing trusted domains will be replaced. This is less secure."
    );
    assert_eq!(confirm.primary, "Trust all");
    assert!(confirm.danger);
    assert_eq!(confirm.secondary, "Cancel");
    let _ = settings::view_with(&app, &state);

    // Cancel: nothing.
    let effects = act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Answer(
            advanced_chat::Confirm::TrustAllLinks(true),
            advanced_chat::Choice::Secondary,
        )),
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(state.chat_confirm, None);
    assert!(!row_value(&advanced(&app), LABEL));

    // "Trust all": the account's list becomes `["*"]`, shown at once.
    act(&mut app, &mut state, Message::AdvancedChat(on.clone()));
    let effects = act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Answer(
            advanced_chat::Confirm::TrustAllLinks(true),
            advanced_chat::Choice::Primary,
        )),
    );
    assert_eq!(trusted_domain_writes(&effects), [vec!["*".to_owned()]]);
    assert_eq!(state.chat_confirm, None);
    assert!(row_value(&advanced(&app), LABEL));

    // Turning it off asks "Stop trusting all links?"; "Disable trust all" writes nothing.
    let off = advanced_chat::toggled(&row_switch(&advanced(&app), LABEL), false);
    assert_eq!(
        off,
        advanced_chat::Message::Ask(advanced_chat::Confirm::TrustAllLinks(false))
    );
    act(&mut app, &mut state, Message::AdvancedChat(off));
    let confirm = advanced_chat::Confirm::TrustAllLinks(false).model();
    assert_eq!(confirm.title, "Stop trusting all links?");
    assert_eq!(
        confirm.body,
        "External link warnings will be shown again. You will need to add trusted domains \
         individually."
    );
    assert_eq!(confirm.primary, "Disable trust all");
    assert!(!confirm.danger);
    assert_eq!(confirm.secondary, "Cancel");
    let effects = act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Answer(
            advanced_chat::Confirm::TrustAllLinks(false),
            advanced_chat::Choice::Primary,
        )),
    );
    assert_eq!(trusted_domain_writes(&effects), [Vec::<String>::new()]);
    assert!(!row_value(&advanced(&app), LABEL));

    // Escape or a click beside the dialog closes it, as Cancel.
    act(&mut app, &mut state, Message::AdvancedChat(on.clone()));
    let effects = act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Dismiss),
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(state, State::default());
}

/// "Hide muted channels by default" (`HideMutedChannelsByDefaultControl`,
/// `AdvancedChatControls.tsx:645-722`): bound to the account's `default_hide_muted_channels`;
/// either way it asks whether every community follows ("Apply to all communities" /
/// "Show in all communities") or only new ones ("New communities only"), and the answer is
/// `SetDefaultHideMutedChannels { hide, apply_to_all }`. Closing the dialog changes nothing.
#[test]
fn hide_muted_default_confirm_choices() {
    const LABEL: &str = "Hide muted channels by default";
    let mut app = app_on(SettingsTab::AdvancedSettings);
    let mut state = State::default();
    assert!(!row_value(&advanced(&app), LABEL));

    let on = advanced_chat::toggled(&row_switch(&advanced(&app), LABEL), true);
    assert_eq!(
        on,
        advanced_chat::Message::Ask(advanced_chat::Confirm::HideMutedChannelsByDefault(true))
    );
    let effects = act(&mut app, &mut state, Message::AdvancedChat(on.clone()));
    assert_eq!(patches(&effects), 0, "asks first: {effects:?}");
    assert_eq!(
        state.chat_confirm,
        Some(advanced_chat::Confirm::HideMutedChannelsByDefault(true))
    );
    let confirm = advanced_chat::Confirm::HideMutedChannelsByDefault(true).model();
    assert_eq!(confirm.title, "Hide muted channels by default?");
    assert_eq!(
        confirm.body,
        "New communities you join will automatically have muted channels hidden. Would you \
         also like to apply this setting to all your existing communities?"
    );
    assert_eq!(confirm.primary, "Apply to all communities");
    assert!(!confirm.danger);
    assert_eq!(confirm.secondary, "New communities only");
    let _ = settings::view_with(&app, &state);

    let off = advanced_chat::Confirm::HideMutedChannelsByDefault(false).model();
    assert_eq!(off.title, "Stop hiding muted channels by default?");
    assert_eq!(
        off.body,
        "New communities you join will no longer have muted channels hidden automatically. \
         Would you also like to show muted channels in all your existing communities?"
    );
    assert_eq!(off.primary, "Show in all communities");
    assert_eq!(off.secondary, "New communities only");

    // The four answers, each from an account whose default is the other value.
    for (hide, choice, apply_to_all) in [
        (true, advanced_chat::Choice::Primary, true),
        (true, advanced_chat::Choice::Secondary, false),
        (false, advanced_chat::Choice::Primary, true),
        (false, advanced_chat::Choice::Secondary, false),
    ] {
        let confirm = advanced_chat::Confirm::HideMutedChannelsByDefault(hide);
        let message = Message::AdvancedChat(advanced_chat::Message::Answer(confirm, choice));
        match settings::update(message.clone(), &app) {
            Outcome::Action(UserAction::SetDefaultHideMutedChannels {
                hide: sent_hide,
                apply_to_all: sent_all,
            }) => assert_eq!((sent_hide, sent_all), (hide, apply_to_all), "{choice:?}"),
            other => panic!("expected an action, got {other:?}"),
        }
        let mut app = app_on(SettingsTab::AdvancedSettings);
        let mut state = State::default();
        if !hide {
            app.apply(CoreEvent::User(UserAction::SetChatSetting(
                ChatSettingChange::HideMutedChannelsByDefault(true),
            )));
        }
        act(
            &mut app,
            &mut state,
            Message::AdvancedChat(advanced_chat::Message::Ask(confirm)),
        );
        let effects = act(&mut app, &mut state, message);
        assert_eq!(state.chat_confirm, None);
        assert!(
            patches(&effects) >= 1,
            "the default is written: {effects:?}"
        );
        assert_eq!(row_value(&advanced(&app), LABEL), hide, "shown at once");
    }

    // Closing the dialog changes nothing.
    let effects = act(&mut app, &mut state, Message::AdvancedChat(on.clone()));
    assert!(effects.is_empty());
    let effects = act(
        &mut app,
        &mut state,
        Message::AdvancedChat(advanced_chat::Message::Dismiss),
    );
    assert!(effects.is_empty(), "{effects:?}");
    assert!(!row_value(&advanced(&app), LABEL));
    assert_eq!(state, State::default());
}

// ---------------------------------------------------------------------------------------
// Parity

/// The value of `key = "value"` in one `[[setting]]` block of the parity list.
fn field<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    block.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"'))
    })
}

#[test]
fn parity_check_passes() {
    let blocks: Vec<&str> = PARITY_LIST.split("[[setting]]").skip(1).collect();
    let entry = |id: &str| {
        blocks
            .iter()
            .copied()
            .find(|block| field(block, "id") == Some(id))
            .unwrap_or_else(|| panic!("`{id}` is not in the parity list"))
    };
    // Built (spec §11).
    for id in [
        "chat-settings-auto-send-gifs",
        "chat-settings-save-gif-favorites",
        "chat-settings-media-buttons",
        "chat-settings-preupload-attachments",
        "chat-settings-strip-tracking",
        "chat-settings-message-action-bar",
        "chat-settings-expression-autocomplete",
        "chat-settings-input-buttons",
        "chat-settings-convert-emoticons",
        "chat-settings-keep-attachments-on-empty-edit",
        "chat-settings-scroll-to-bottom-on-send",
        "chat-settings-skip-mark-all-as-read-confirmation",
        "chat-settings-double-click-message-actions",
        "section-chat_settings-display-media",
        "section-chat_settings-link-previews",
        "section-chat_settings-reactions",
        "section-chat_settings-spoilers",
    ] {
        let block = entry(id);
        assert_eq!(field(block, "status"), Some("done"), "`{id}`");
        assert_eq!(field(block, "owner"), Some("4"), "`{id}`");
        assert_eq!(field(block, "tab"), Some("chat_settings"), "`{id}`");
    }
    for id in [
        "section-chat_settings-display-media",
        "section-chat_settings-link-previews",
        "section-chat_settings-reactions",
        "section-chat_settings-spoilers",
    ] {
        assert_eq!(field(entry(id), "section"), Some("display"), "`{id}`");
    }
    // Built by Daily use (sub-project 8; Daily use spec §10, Tasks 22c and 37c).
    for id in [
        "chat-settings-hide-muted-channels",
        "chat-settings-trust-domains",
    ] {
        let block = entry(id);
        assert_eq!(field(block, "status"), Some("done"), "`{id}`");
        assert_eq!(field(block, "owner"), Some("8"), "`{id}`");
        assert_eq!(field(block, "tab"), Some("chat_settings"), "`{id}`");
    }
    // Not built here: planned, with a note that says why and where.
    for id in [
        "chat-settings-search-engines",
        "chat-settings-translators",
        "chat-settings-reverse-image-search",
    ] {
        let block = entry(id);
        assert_eq!(field(block, "status"), Some("planned"), "`{id}`");
        assert!(
            field(block, "note").is_some(),
            "`{id}` says why it is not built"
        );
    }
    // Every chat setting has a status and an owner.
    for block in blocks
        .iter()
        .filter(|block| field(block, "tab") == Some("chat_settings"))
    {
        let id = field(block, "id").expect("an id");
        assert!(
            matches!(field(block, "status"), Some("done" | "planned" | "dropped")),
            "`{id}`"
        );
        assert!(field(block, "owner").is_some(), "`{id}`");
    }
}
