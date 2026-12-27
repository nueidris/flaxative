//! The tray icon and its menu (Desktop shell plan, Task 8; spec §6).
//!
//! [`tray_model`] is a pure selector over the client ([`ClientView`], multi-instance plan Task
//! 11): the tooltip (`D/DesktopTray.ts:312-315`, `D/UnreadBadge.ts`), the unread dot, the
//! colours and the menu in the original's order (`D/DesktopTray.ts:407-532`), with the
//! original's strings (`D/MainI18n.ts:57-117`, `{appName}` = [`APP_NAME`]). [`sync`] runs
//! after every [`App::apply`](crate::App::apply) and sends the model to the runtime only when
//! it changed ([`ShellCommand::Tray`], or [`ShellCommand::RemoveTray`] when there is none any
//! more).
//!
//! [`reduce`] stores the platform's [`TrayAvailability`] in [`ShellState::tray`] and gives
//! each [`TrayAction`] the existing action it stands for (the mute and deafen buttons,
//! leaving voice, the status, the updater, turning the camera off) or a shell command.
//!
//! While quick share is offered (Game activity spec §10) the voice rows have "Stream <game>"
//! before "Disconnect", the game's name isolated as a channel name is.
//!
//! While streaming privacy hides personal information (Settings spec §11) the menu names no
//! private channel: a group DM call's row is "Disconnect from voice". The tooltip and the
//! other rows never carry a name.
//!
//! While the camera is on (Camera spec §12, §16 D9) the menu has "Turn off camera" after
//! "Deafen" and the tooltip ends with " - Camera on": with the window hidden, the tray is
//! what shows that the camera is live ([`crate::voice::camera::indication`]).
//!
//! "Accounts ▸" (multi-instance spec §7, plan Task 28) follows "Status": a row per account in
//! rail order, the front one checked, then "Add an account". It is shown also with one
//! account. A row shows the window here; the [`Client`](crate::Client) brings the account to
//! the front or starts adding one.
//!
//! While the window wears the user's CSS theme the menu has "Turn off custom theme" before
//! "Restart": the way out of a theme that leaves the client unusable. The settings turn it on
//! again.
//!
//! The window's visibility is not this module's: the window rules (Task 9, [`super::window`])
//! own it and every show / hide decision. The first row and the icon's click read
//! [`WindowState::shown`](super::WindowState::shown), the rows ask for a change with
//! [`window::request`], and the rule that a hidden window is shown again when the tray goes
//! away (`D/DesktopTray.ts:594-600`) is the window module's, fed by [`ShellState::tray`].

use fluxer_proto::UserStatus;
use fluxer_proto::update::Channel as ReleaseChannel;

use super::ShellState;
use super::ports::{
    BadgeState, ShellAction, ShellCommand, ShellEvent, TrayAccount, TrayAction, TrayAppearance,
    TrayAvailability, TrayItem, TrayModel,
};
use super::window::{self, WindowIntent};
use crate::chat::port::ClipboardWrite;
use crate::client::ClientView;
use crate::effect::{Effect, Effects, WindowCommand};
use crate::event::{CoreEvent, UserAction};
use crate::update::{BuildInfo, UpdateAction, UpdateState, UpdateStatus};
use crate::voice::camera::CameraAction;

/// The shared product display name for this build.
pub use crate::APP_DISPLAY_NAME as APP_NAME;

/// `desktop.tray.status*`, in the original's order (`D/DesktopTray.ts:458-463`).
const STATUSES: [(UserStatus, &str); 4] = [
    (UserStatus::Online, "Online"),
    (UserStatus::Idle, "Idle"),
    (UserStatus::Dnd, "Do not disturb"),
    (UserStatus::Invisible, "Invisible"),
];

/// The submenu that lists the accounts (`desktop.tray.accounts`; multi-instance spec §7).
pub const ACCOUNTS: &str = "Accounts";

/// The last row of [`ACCOUNTS`] (multi-instance spec §7, §6.3).
pub const ADD_AN_ACCOUNT: &str = "Add an account";

/// The tray row that turns the camera off, while it is on (a native addition: Camera spec
/// §12, §16 D9; the window can be closed to the tray with the camera live).
pub const TURN_OFF_CAMERA: &str = "Turn off camera";

/// The tray row that takes the user's CSS theme off, while the window wears it.
pub const TURN_OFF_THEME: &str = "Turn off custom theme";

/// What the tooltip ends with while the camera is on (Camera spec §13.3, §16 D9).
pub const CAMERA_ON_SUFFIX: &str = " - Camera on";

/// Unicode's first strong isolate and pop directional isolate, around a channel name
/// (`DC/BidiIsolation.ts`).
const FSI: char = '\u{2068}';
const PDI: char = '\u{2069}';

/// The tray icon and its menu as the client stands, or `None` when no icon is shown: before
/// the settings are loaded, with "Show tray icon" off, before the platform said whether it
/// has a tray, and with [`TrayAvailability::Disabled`] (`--no-tray`). A tray host that is
/// missing ([`TrayAvailability::NoHost`], [`TrayAvailability::NoWatcher`]) keeps the model:
/// the item stays registered for a host that appears later (spec §6).
///
/// The unread dot and tooltip follow the client's badge (every account's, multi-instance spec
/// §7); the status shown is the front account's (a row sets every account's, which
/// [`Client`](crate::Client) sees to, spec §7 and §16 Q2); the voice rows are the account in
/// a call.
#[must_use]
pub fn tray_model(view: &ClientView<'_>) -> Option<TrayModel> {
    model(view, &view.machine.shell)
}

/// [`tray_model`] with the machine's shell state read from `shell`, which [`sync`] is writing.
fn model(view: &ClientView<'_>, shell: &ShellState) -> Option<TrayModel> {
    let settings = view.machine.settings.as_ref()?;
    if !settings.shell.show_tray_icon {
        return None;
    }
    match shell.tray {
        None | Some(TrayAvailability::Disabled) => return None,
        Some(
            TrayAvailability::Available | TrayAvailability::NoHost | TrayAvailability::NoWatcher,
        ) => {}
    }
    let camera_on = view
        .accounts
        .iter()
        .any(|(_, app)| app.voice.camera.is_on());
    let accounts = accounts(view);
    Some(TrayModel {
        tooltip: tooltip(shell.badge, camera_on),
        indicator: indicator(shell.badge),
        appearance: if settings.shell.colored_tray_icon {
            TrayAppearance::Colored
        } else {
            TrayAppearance::Mono
        },
        menu: menu(view, shell, camera_on, &accounts),
        accounts,
    })
}

/// The accounts "Accounts ▸" lists: every account of the view in rail order (the one being
/// added has none), called as the rail calls it (the machine's briefs; a store on its own,
/// which has none, by its instance's host, as the rail calls a lone account).
fn accounts(view: &ClientView<'_>) -> Vec<TrayAccount> {
    view.accounts
        .iter()
        .map(|(key, app)| TrayAccount {
            key: *key,
            label: view
                .machine
                .accounts
                .iter()
                .find(|brief| brief.key == *key)
                .map_or_else(
                    || crate::selectors::accounts::host_label(&app.session.instance),
                    |brief| brief.label.clone(),
                ),
            front: view.front == Some(*key),
        })
        .collect()
}

/// "Accounts ▸" (multi-instance spec §7): a row per account, the front one checked (a click
/// brings it to the front), then "Add an account". Shown also with one account; not without
/// any (the login screen of a first start).
fn accounts_submenu(accounts: &[TrayAccount]) -> Option<TrayItem> {
    if accounts.is_empty() {
        return None;
    }
    let mut items: Vec<TrayItem> = accounts
        .iter()
        .map(|account| TrayItem::Radio {
            label: account.label.clone(),
            action: TrayAction::Account(account.key),
            checked: account.front,
        })
        .collect();
    items.push(TrayItem::Separator);
    items.push(action(ADD_AN_ACCOUNT, TrayAction::AddAccount));
    Some(TrayItem::Submenu {
        label: ACCOUNTS.to_owned(),
        items,
    })
}

/// `getTrayToolTip` (`D/DesktopTray.ts:312-315`) with `describeUnreadBadge`
/// (`D/UnreadBadge.ts`), and [`CAMERA_ON_SUFFIX`] while the camera is on.
fn tooltip(badge: BadgeState, camera_on: bool) -> String {
    let mut tooltip = unread_tooltip(badge);
    if camera_on {
        tooltip.push_str(CAMERA_ON_SUFFIX);
    }
    tooltip
}

fn unread_tooltip(badge: BadgeState) -> String {
    match badge {
        BadgeState::None | BadgeState::Count(0) => APP_NAME.to_owned(),
        // `desktop.badge.unreadMessages`.
        BadgeState::Dot => format!("{APP_NAME} - Unread messages"),
        // `desktop.badge.unreadMessagesCount`, the count as `toLocaleString` writes it in
        // English.
        BadgeState::Count(count) => {
            format!("{APP_NAME} - Unread messages: {}", grouped(count))
        }
    }
}

/// The red dot: the badge is not empty (a dot for a count too).
fn indicator(badge: BadgeState) -> bool {
    !matches!(badge, BadgeState::None | BadgeState::Count(0))
}

/// `12345` → `12,345`.
fn grouped(count: u32) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn action(label: impl Into<String>, action: TrayAction) -> TrayItem {
    TrayItem::Action {
        label: label.into(),
        action,
        enabled: true,
    }
}

/// A separator, unless the menu already ends with one (the original's optional rows can leave
/// two in a row, which the menu hosts collapse).
fn separator(menu: &mut Vec<TrayItem>) {
    if !matches!(menu.last(), Some(TrayItem::Separator) | None) {
        menu.push(TrayItem::Separator);
    }
}

/// `buildTrayMenu` (`D/DesktopTray.ts:407-532`); of the original's custom CSS row only the half
/// that turns it off ([`TURN_OFF_THEME`]). "Accounts ▸" follows "Status" as in the original
/// (`D/DesktopTray.ts:467-470`), but it is shown also with one account and ends with "Add an
/// account" (multi-instance spec §7).
fn menu(
    view: &ClientView<'_>,
    shell: &ShellState,
    camera_on: bool,
    accounts: &[TrayAccount],
) -> Vec<TrayItem> {
    let machine = view.machine;
    let mut menu = Vec::new();
    // The window is shown and not minimised (as the window module knows it): the row hides it.
    if shell.window.shown() {
        menu.push(action(format!("Hide {APP_NAME}"), TrayAction::HideWindow));
    } else {
        menu.push(action(format!("Show {APP_NAME}"), TrayAction::ShowWindow));
    }
    menu.push(action("Open settings", TrayAction::OpenSettings));
    separator(&mut menu);
    let current = view.front_app().and_then(crate::presence::own_status);
    menu.push(TrayItem::Submenu {
        label: "Status".to_owned(),
        items: STATUSES
            .into_iter()
            .map(|(status, label)| TrayItem::Radio {
                label: label.to_owned(),
                checked: current.as_ref() == Some(&status),
                action: TrayAction::SetStatus(status),
            })
            .collect(),
    });
    menu.extend(accounts_submenu(accounts));
    // The account in a call (one call for the client, multi-instance spec §8).
    let in_call = view
        .accounts
        .iter()
        .map(|(_, app)| *app)
        .find(|app| app.session.user().is_some() && app.voice.connection.is_live());
    if let Some(app) = in_call {
        let hide_names = crate::settings::streamer::masks_in(machine).personal_information;
        separator(&mut menu);
        let local = machine.voice.local;
        menu.push(action(
            if local.self_mute {
                "Unmute microphone"
            } else {
                "Mute microphone"
            },
            TrayAction::ToggleMute,
        ));
        menu.push(action(
            if local.self_deaf {
                "Undeafen"
            } else {
                "Deafen"
            },
            TrayAction::ToggleDeafen,
        ));
        // No "Turn on camera" row: the camera is never started from a menu that shows no
        // picture (Camera spec §12).
        if app.voice.camera.is_on() {
            menu.push(action(TURN_OFF_CAMERA, TrayAction::TurnOffCamera));
        }
        // "Stream <game>" while quick share is offered (Game activity spec §10).
        if let Some(offer) = crate::games::rules::quick_share(app) {
            menu.push(action(
                format!("Stream {FSI}{}{PDI}", offer.name),
                TrayAction::StreamGame,
            ));
        }
        let channel_name = app
            .voice
            .connection
            .target()
            .and_then(|target| app.channels.by_id.get(&target.channel_id))
            // While streaming privacy hides personal information, a private channel's name
            // (a group DM's, often its members' names) is not shown (Settings spec §11).
            .filter(|channel| channel.guild_id.is_some() || !hide_names)
            .and_then(|channel| channel.name.as_deref())
            .filter(|name| !name.is_empty());
        menu.push(action(
            match channel_name {
                Some(name) => format!("Disconnect from {FSI}{name}{PDI}"),
                None => "Disconnect from voice".to_owned(),
            },
            TrayAction::DisconnectVoice,
        ));
    } else if camera_on {
        // The camera outlives the room only briefly (spec §6.1); the row stays while it does,
        // so that a hidden window keeps an indication (spec §13.3).
        separator(&mut menu);
        menu.push(action(TURN_OFF_CAMERA, TrayAction::TurnOffCamera));
    }
    separator(&mut menu);
    if update_offered(&machine.update) {
        menu.push(action(
            format!("Update {APP_NAME} now"),
            TrayAction::UpdateNow,
        ));
    }
    if !matches!(machine.update.status, UpdateStatus::Disabled(_)) {
        menu.push(action("Check for updates", TrayAction::CheckForUpdates));
    }
    if machine.update.build().is_some() {
        menu.push(action("Copy build info", TrayAction::CopyBuildInfo));
    }
    if shell.custom_theme {
        separator(&mut menu);
        menu.push(action(TURN_OFF_THEME, TrayAction::TurnOffTheme));
    }
    separator(&mut menu);
    menu.push(action(format!("Restart {APP_NAME}"), TrayAction::Restart));
    menu.push(action(format!("Quit {APP_NAME}"), TrayAction::Quit));
    menu
}

/// A newer release waits for the user (`getDesktopUpdateState().available`): offered, or
/// downloaded and verified.
fn update_offered(update: &UpdateState) -> bool {
    matches!(
        update.status,
        UpdateStatus::Available { .. } | UpdateStatus::Ready { .. }
    )
}

/// "Copy build info": the release channel, the version (`dev` for a development build) and
/// the commit, after `formatClientBuildInfo`'s first part (`{channel} Desktop {version}`).
#[must_use]
pub fn build_info_line(build: &BuildInfo) -> String {
    let channel = match build.channel {
        ReleaseChannel::Nightly => "Nightly",
        ReleaseChannel::Stable => "Stable",
    };
    let version = build
        .version
        .as_ref()
        .map_or_else(|| "dev".to_owned(), ToString::to_string);
    format!("{channel} Desktop {version} ({})", build.commit)
}

/// Reduces what the tray is about: the platform's [`ShellEvent::TrayAvailability`] (stored
/// for the window rules, which run after this) and the menu's rows. Returns the existing
/// actions the rows stand for, which the store applies right after this event.
pub(crate) fn reduce(
    shell: &mut ShellState,
    update: &UpdateState,
    in_front: bool,
    event: &CoreEvent,
    effects: &mut Effects<'_>,
) -> Vec<CoreEvent> {
    match event {
        CoreEvent::Shell(ShellEvent::TrayAvailability(availability)) => {
            shell.tray = Some(*availability);
            Vec::new()
        }
        CoreEvent::User(UserAction::Shell(ShellAction::Tray(action))) => {
            on_action(shell, update, in_front, action, effects)
        }
        _ => Vec::new(),
    }
}

/// What a row does (`D/DesktopTray.ts:345-354,407-532`, the renderer's side in
/// `feat/platform/utils/DesktopTrayBridge.ts`).
fn on_action(
    shell: &mut ShellState,
    update: &UpdateState,
    in_front: bool,
    action: &TrayAction,
    effects: &mut Effects<'_>,
) -> Vec<CoreEvent> {
    let user = |action: UserAction| vec![CoreEvent::User(action)];
    match action {
        // The icon's click: hide when shown, not minimised and in front, else show and raise
        // (#1545).
        TrayAction::ToggleWindow => {
            window::request(shell, WindowIntent::Toggle { in_front }, effects);
            Vec::new()
        }
        TrayAction::HideWindow => {
            window::request(shell, WindowIntent::Hide, effects);
            Vec::new()
        }
        TrayAction::ShowWindow => {
            window::request(shell, WindowIntent::Show, effects);
            Vec::new()
        }
        TrayAction::OpenSettings => {
            window::request(shell, WindowIntent::Show, effects);
            user(UserAction::OpenSettings(None))
        }
        TrayAction::SetStatus(status) => user(UserAction::SetStatus {
            status: status.clone(),
            duration: None,
        }),
        TrayAction::ToggleMute => user(UserAction::ToggleSelfMute),
        TrayAction::ToggleDeafen => user(UserAction::ToggleSelfDeaf),
        TrayAction::DisconnectVoice => user(UserAction::LeaveVoice),
        // As the camera button: the window stays as it is.
        TrayAction::TurnOffCamera => user(UserAction::Camera(CameraAction::TurnOff)),
        // As the stream button (Game activity spec §10); shown while quick share is offered.
        TrayAction::StreamGame => user(UserAction::QuickShareGame),
        // `startDesktopUpdateFromShell`: the header button's click.
        TrayAction::UpdateNow => user(UserAction::Update(UpdateAction::ButtonClicked)),
        TrayAction::CheckForUpdates => user(UserAction::Update(UpdateAction::CheckNow)),
        TrayAction::CopyBuildInfo => {
            if let Some(build) = update.build() {
                effects.push(Effect::Clipboard(ClipboardWrite::Text(build_info_line(
                    build,
                ))));
            }
            Vec::new()
        }
        // The updater's relaunch path, without `--autostart` (spec §6).
        TrayAction::Restart => {
            effects.push(Effect::Shell(ShellCommand::Restart));
            Vec::new()
        }
        // The existing shutdown (spec §6).
        TrayAction::Quit => {
            effects.push(Effect::Window(WindowCommand::Quit));
            Vec::new()
        }
        // The theme is the window's own; a hidden one stays hidden.
        TrayAction::TurnOffTheme => {
            effects.push(Effect::Window(WindowCommand::TurnOffTheme));
            Vec::new()
        }
        // "Accounts ▸" (multi-instance spec §7): the window is shown, as the original's
        // `requestAccountSwitch` and `requestAccountSwitcher` show it; the client brings the
        // account to the front or starts adding one (`Client::tray_accounts`). A store on its
        // own has nothing more to do.
        TrayAction::Account(_) | TrayAction::AddAccount => {
            window::request(shell, WindowIntent::Show, effects);
            Vec::new()
        }
    }
}

/// Sends the tray model when it changed since the last one sent, and removes the icon when
/// there is none any more (the window rules show a hidden window then). Runs after every
/// event, on the client the event left; `shell` is the machine's shell state being written
/// (the view's `machine.shell` is what it was before), the badge [`badge::follow`] just set
/// included.
///
/// [`badge::follow`]: super::badge::follow
pub(crate) fn sync(view: &ClientView<'_>, shell: &mut ShellState, effects: &mut Vec<Effect>) {
    let model = model(view, shell);
    if model == shell.tray_model {
        return;
    }
    match &model {
        Some(model) => effects.push(Effect::Shell(ShellCommand::Tray(model.clone()))),
        None => effects.push(Effect::Shell(ShellCommand::RemoveTray)),
    }
    shell.tray_model = model;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CoreConfig;
    use crate::client::test_support::{all_read, general_unread, loaded, ready_with, two};
    use crate::client::{AccountKey, Client, ClientEvent, ClientLoad};
    use crate::machine::settings::{AccountRecord, AccountsStored};
    use crate::persist::LocalSettings;

    /// The devserver's first world: every instance here is a local one.
    fn first() -> url::Url {
        url::Url::parse("http://127.0.0.1:4567/").expect("instance URL")
    }

    /// The devserver's second world.
    fn second() -> url::Url {
        url::Url::parse("http://localhost:4568/").expect("instance URL")
    }

    fn key(n: u32) -> AccountKey {
        AccountKey::from_stored(n).expect("a key")
    }

    /// A client of two stored accounts, `a1` on the first world and `a2` (in front) on the
    /// second, with the tray the platform has. Neither has a token: nothing signs in.
    fn two_accounts() -> Client {
        let record = |n: u32, instance: url::Url, name: &str| AccountRecord {
            key: key(n),
            instance,
            user_id: None,
            username: Some(name.to_owned()),
            avatar: None,
            collapsed: false,
        };
        let mut settings = LocalSettings::new(uuid::Uuid::from_u128(7), String::new());
        settings.instance_url = first();
        let load = ClientLoad {
            machine: settings.split().0,
            stored: AccountsStored {
                accounts: vec![record(1, first(), "charles"), record(2, second(), "otto")],
                front: Some(key(2)),
                next_key: 3,
                last_instance: None,
            },
            accounts: Vec::new(),
        };
        let (mut client, _) = Client::from_load(CoreConfig::new(first()), load);
        client.apply(ClientEvent::Machine(CoreEvent::Shell(
            ShellEvent::TrayAvailability(TrayAvailability::Available),
        )));
        client
    }

    fn tray(action: TrayAction) -> CoreEvent {
        CoreEvent::User(UserAction::Shell(ShellAction::Tray(action)))
    }

    /// The model the client holds (the one it sent last).
    fn held(client: &Client) -> TrayModel {
        client
            .machine()
            .shell
            .tray_model
            .clone()
            .expect("a tray model")
    }

    /// The rows of "Accounts ▸": (label, action, checked), "---" for the separator.
    fn accounts_rows(model: &TrayModel) -> Vec<(String, Option<TrayAction>, bool)> {
        let submenu = model
            .menu
            .iter()
            .find_map(|item| match item {
                TrayItem::Submenu { label, items } if label == ACCOUNTS => Some(items),
                _ => None,
            })
            .expect("an Accounts submenu");
        submenu
            .iter()
            .map(|item| match item {
                TrayItem::Radio {
                    label,
                    action,
                    checked,
                } => (label.clone(), Some(action.clone()), *checked),
                TrayItem::Action { label, action, .. } => {
                    (label.clone(), Some(action.clone()), false)
                }
                TrayItem::Separator => ("---".to_owned(), None, false),
                TrayItem::Submenu { label, .. } => (label.clone(), None, false),
            })
            .collect()
    }

    fn shown_window(effects: &[(Option<AccountKey>, Effect)]) -> bool {
        effects
            .iter()
            .any(|(_, effect)| matches!(effect, Effect::Window(WindowCommand::Show)))
    }

    /// Hides the window, so a row that shows it shows.
    fn hide(client: &mut Client) {
        client.apply(ClientEvent::Machine(CoreEvent::User(UserAction::Shell(
            ShellAction::Window(crate::shell::WindowRequest::Hidden),
        ))));
        assert!(!client.machine().shell.window.shown(), "hidden");
    }

    fn labels(menu: &[TrayItem]) -> Vec<String> {
        menu.iter()
            .map(|item| match item {
                TrayItem::Action { label, .. }
                | TrayItem::Radio { label, .. }
                | TrayItem::Submenu { label, .. } => label.clone(),
                TrayItem::Separator => "---".to_owned(),
            })
            .collect()
    }

    #[test]
    fn tray_model_of_solo_view_unchanged() {
        // The model the store sent after its last event is the model of its solo view, and
        // it is the one-account tray of the Desktop shell plan: the badge in the tooltip and
        // the dot, the status of the store's account.
        let app = ready_with(|_| {});
        let model = tray_model(&ClientView::solo(&app)).expect("a tray");
        assert_eq!(Some(&model), app.machine.shell.tray_model.as_ref());
        assert_eq!(model.tooltip, "Aurora - Unread messages: 1");
        assert!(model.indicator);
        assert_eq!(model.appearance, TrayAppearance::Colored);
        let labels = labels(&model.menu);
        assert_eq!(labels[..3], ["Hide Aurora", "Open settings", "---"]);
        assert_eq!(labels[3], "Status");
        assert_eq!(
            labels[labels.len() - 2..],
            ["Restart Aurora", "Quit Aurora"]
        );

        // Logged out: the same rows, no badge.
        let out = loaded();
        let model = tray_model(&ClientView::solo(&out)).expect("a tray");
        assert_eq!(Some(&model), out.machine.shell.tray_model.as_ref());
        assert_eq!(model.tooltip, APP_NAME);
        assert!(!model.indicator);
    }

    #[test]
    fn tray_unread_is_any_account_unread() {
        let read = ready_with(all_read);
        let unread = ready_with(general_unread);
        assert!(
            !tray_model(&ClientView::solo(&read))
                .expect("a tray")
                .indicator
        );

        for view in [two(&read, &unread), two(&unread, &read)] {
            let mut shell = view.machine.shell.clone();
            let mut effects = Vec::new();
            crate::shell::badge::follow(
                &view,
                &mut shell,
                &CoreEvent::User(UserAction::WindowFocus(true)),
                None,
                false,
                &mut effects,
            );
            sync(&view, &mut shell, &mut effects);
            assert_eq!(shell.badge, BadgeState::Dot);
            let model = shell.tray_model.clone().expect("a tray");
            assert!(model.indicator, "{view:?}");
            assert_eq!(model.tooltip, "Aurora - Unread messages");
            // Sent: the view's machine held a store's own model, which lists one account
            // (plan Task 28: "Accounts ▸" lists the view's accounts).
            assert_eq!(model.accounts.len(), 2, "{view:?}");
            let sent = effects.iter().any(|effect| {
                matches!(effect, Effect::Shell(ShellCommand::Tray(sent)) if *sent == model)
            });
            assert!(sent, "{view:?}");
        }
    }

    #[test]
    fn tray_lists_accounts_and_add() {
        let client = two_accounts();
        let model = held(&client);
        assert_eq!(
            model.accounts,
            vec![
                TrayAccount {
                    key: key(1),
                    label: "127.0.0.1:4567".to_owned(),
                    front: false,
                },
                TrayAccount {
                    key: key(2),
                    label: "localhost:4568".to_owned(),
                    front: true,
                },
            ]
        );
        assert_eq!(
            accounts_rows(&model),
            vec![
                (
                    "127.0.0.1:4567".to_owned(),
                    Some(TrayAction::Account(key(1))),
                    false
                ),
                (
                    "localhost:4568".to_owned(),
                    Some(TrayAction::Account(key(2))),
                    true
                ),
                ("---".to_owned(), None, false),
                (
                    ADD_AN_ACCOUNT.to_owned(),
                    Some(TrayAction::AddAccount),
                    false
                ),
            ]
        );
        // After "Status", as in the original.
        let labels = labels(&model.menu);
        let status = labels.iter().position(|label| label == "Status");
        assert_eq!(
            labels.iter().position(|label| label == ACCOUNTS),
            status.map(|at| at + 1),
            "{labels:?}"
        );

        // With one account too (spec §7): a store on its own lists itself, by its host.
        let app = ready_with(|_| {});
        let model = tray_model(&ClientView::solo(&app)).expect("a tray");
        assert_eq!(
            accounts_rows(&model),
            vec![
                (
                    "fluxer.forked.io".to_owned(),
                    Some(TrayAction::Account(AccountKey::FIRST)),
                    true
                ),
                ("---".to_owned(), None, false),
                (
                    ADD_AN_ACCOUNT.to_owned(),
                    Some(TrayAction::AddAccount),
                    false
                ),
            ]
        );
        // Only "Add an account" joins `ALL`: an account's row carries data.
        assert!(TrayAction::ALL.contains(&TrayAction::AddAccount));
        assert!(
            !TrayAction::ALL
                .iter()
                .any(|action| matches!(action, TrayAction::Account(_)))
        );
    }

    #[test]
    fn tray_account_row_brings_it_forward() {
        // The runtime sends the tray's rows as machine events; the front path is checked too.
        type Wrap = fn(CoreEvent) -> ClientEvent;
        let paths: [(&str, Wrap); 2] = [
            ("machine", ClientEvent::Machine),
            ("front", ClientEvent::Front),
        ];
        for (path, wrap) in paths {
            let mut client = two_accounts();
            hide(&mut client);
            let effects = client.apply(wrap(tray(TrayAction::Account(key(1)))));
            assert_eq!(client.front(), Some(key(1)), "{path}");
            assert!(
                shown_window(&effects),
                "{path}: the window is shown, {effects:?}"
            );
            assert!(
                effects.iter().any(|(_, effect)| matches!(
                    effect,
                    Effect::Persist(crate::persist::PersistOp::SaveAccounts(stored))
                        if stored.front == Some(key(1))
                )),
                "{path}: the front is saved, {effects:?}"
            );
            // The tray follows: the row now checked is a1's.
            let rows = accounts_rows(&held(&client));
            assert!(rows[0].2 && !rows[1].2, "{path}: {rows:?}");

            // The front account's row changes nothing but the window.
            let effects = client.apply(wrap(tray(TrayAction::Account(key(1)))));
            assert_eq!(client.front(), Some(key(1)), "{path}");
            assert!(
                !effects
                    .iter()
                    .any(|(_, effect)| matches!(effect, Effect::Persist(_))),
                "{path}: {effects:?}"
            );

            // A row of an account the client no longer lists does nothing.
            client.apply(wrap(tray(TrayAction::Account(key(9)))));
            assert_eq!(client.front(), Some(key(1)), "{path}");

            // While an account is being added, a row gives it up and brings its account
            // forward, as a press in the rail does.
            client.apply(ClientEvent::Client(crate::ClientAction::StartAdding {
                instance: None,
            }));
            assert!(client.adding().is_some(), "{path}");
            client.apply(wrap(tray(TrayAction::Account(key(2)))));
            assert!(client.adding().is_none(), "{path}");
            assert_eq!(client.front(), Some(key(2)), "{path}");
            assert_eq!(client.shown().key, key(2), "{path}");
        }
    }

    #[test]
    fn tray_add_account_starts_adding() {
        type Wrap = fn(CoreEvent) -> ClientEvent;
        let paths: [(&str, Wrap); 2] = [
            ("machine", ClientEvent::Machine),
            ("front", ClientEvent::Front),
        ];
        for (path, wrap) in paths {
            let mut client = two_accounts();
            hide(&mut client);
            let effects = client.apply(wrap(tray(TrayAction::AddAccount)));
            assert!(
                shown_window(&effects),
                "{path}: the window is shown, {effects:?}"
            );
            let adding = client.adding().expect("an account is being added");
            // A fresh key, on the front account's instance.
            assert_eq!(adding.key, key(3), "{path}");
            assert_eq!(adding.app.session.instance, second(), "{path}");
            assert_eq!(client.shown().key, key(3), "{path}");
            // The tray lists the accounts, not the one being added.
            let model = held(&client);
            let keys: Vec<_> = model.accounts.iter().map(|account| account.key).collect();
            assert_eq!(keys, vec![key(1), key(2)], "{path}");

            // Again while it is being added: ignored, its screen shows already.
            client.apply(wrap(tray(TrayAction::AddAccount)));
            assert_eq!(
                client.adding().map(|adding| adding.key),
                Some(key(3)),
                "{path}"
            );
        }

        // A store on its own shows the window and has nothing more to do.
        let mut app = ready_with(|_| {});
        app.apply(tray(TrayAction::ToggleWindow));
        let effects = app.apply(tray(TrayAction::AddAccount));
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::Window(WindowCommand::Show))),
            "{effects:?}"
        );
    }

    #[test]
    fn tray_keeps_the_key_of_the_only_account() {
        // Left with one account whose key is not the first (review of PR #1395): the store's
        // own events keep the tray its key, not `AccountKey::FIRST`.
        let mut client = two_accounts();
        client.apply(ClientEvent::Client(crate::ClientAction::Remove(key(1))));
        let fronts = |client: &Client| -> Vec<(AccountKey, bool)> {
            held(client)
                .accounts
                .iter()
                .map(|account| (account.key, account.front))
                .collect()
        };
        assert_eq!(fronts(&client), vec![(key(2), true)]);

        hide(&mut client);
        client.apply(ClientEvent::Account(
            key(2),
            CoreEvent::User(UserAction::WindowFocus(true)),
        ));
        client.apply(ClientEvent::Front(tray(TrayAction::ToggleWindow)));
        assert_eq!(fronts(&client), vec![(key(2), true)]);
        assert_eq!(
            accounts_rows(&held(&client))[0].1,
            Some(TrayAction::Account(key(2)))
        );
    }

    #[test]
    fn tray_unread_is_the_sum() {
        // `ready.json` has one mention in "general": two such accounts make two.
        let first_app = ready_with(|_| {});
        let second_app = ready_with(|_| {});
        let one = tray_model(&ClientView::solo(&first_app)).expect("a tray");
        assert_eq!(one.tooltip, "Aurora - Unread messages: 1");

        let view = two(&first_app, &second_app);
        let mut shell = view.machine.shell.clone();
        let mut effects = Vec::new();
        crate::shell::badge::follow(
            &view,
            &mut shell,
            &CoreEvent::User(UserAction::WindowFocus(true)),
            None,
            false,
            &mut effects,
        );
        sync(&view, &mut shell, &mut effects);
        assert_eq!(shell.badge, BadgeState::Count(2));
        let model = shell.tray_model.clone().expect("a tray");
        assert!(model.indicator);
        assert_eq!(model.tooltip, "Aurora - Unread messages: 2");
        assert!(
            effects.iter().any(
                |effect| matches!(effect, Effect::Shell(ShellCommand::Tray(sent)) if *sent == model)
            ),
            "{effects:?}"
        );
        // Both accounts are listed, the front one checked.
        let fronts: Vec<_> = model
            .accounts
            .iter()
            .map(|account| (account.key, account.front))
            .collect();
        assert_eq!(fronts, vec![(AccountKey::FIRST, true), (key(2), false)]);
    }
}
