# Desktop shell parity

Where the native client stands on every item of the original client's desktop shell, at the
end of the Desktop shell sub-project (6): every row of the Desktop shell spec's inventory
(§3 "What the original does", numbered as there, in the Area column) and every cell of its
platform matrix (§4). The in-game overlay (#705) was sub-project 11 (spec §14, §18 Q1); only
its feasibility spike was done here (Desktop shell 5), and its own list, row 96 onwards, is
`docs/parity/overlay.md`.

Status is one of:

- `done`: built; the last column names the native module (and its screenshot test, for a
  settings page), and after "Partial:" what of the original is still missing, with its
  `follow-up` issue.
- `later (N)`: built by sub-project N of the program overview (13–20 = the follow-ups of User settings, Settings spec §4.2, with 20 = the parity remainder), with
  spec §3's or §15's reason.
- `not planned`: will not be built; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks the inventory as it checks the
other lists: every row has a status, a `later` names its sub-project, a `not planned` gives a
reason, and no row is left `later (6)` now that sub-project 6 has built its UI. The platform
matrix is not a status table and is not checked. `crates/flaxative-ui/tests/screenshot_suite.rs`
checks that every desktop-shell screenshot (`SHELL_SCREENS`) is named here.

Fork paths as in the spec (`D/` = `fluxer_desktop/src/main/`, `DC/` =
`fluxer_desktop/src/common/`, `N/` = `fluxer_desktop/native/`, `feat/` =
`fluxer_app/src/features/`, `IPC/` = the desktop bridge types). Native paths: `core/shell/` =
`crates/flaxative-core/src/shell/`, `platform/` = `crates/flaxative-platform/src/`, `ui/` =
`crates/flaxative-ui/src/`, `shell_rt` and `shortcuts_rt` = `apps/flaxative/src/{shell_rt,shortcuts_rt}.rs`.
Screenshots are the golden images of `crates/flaxative-ui/tests/screenshots.rs`, with a reference
copy in `docs/screenshots/`.

## Tray

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Tray (1) | Tray icon, created after the main window, only when "Show tray icon" is on (`D/DesktopTray.ts`, `D/index.ts`) | done | `core/shell/tray.rs` (Desktop shell 8), `platform/tray/` (20–22), made by `shell_rt` (33); `--no-tray` turns it off; without a tray host Settings → Desktop says why (38, spec §18 Q6); screenshot `settings_desktop_no_tray` |
| Tray (2) | Linux: one tray per process, toggling needs a restart (`D/DesktopTray.ts:561-632`, `DesktopSettingsTab.tsx`) | done | `platform/tray/linux.rs` (StatusNotifierItem through `ksni`, Desktop shell 2, 21): the item is registered and unregistered on the bus, no restart needed |
| Tray (3) | Click toggles the window, double click shows it (`D/DesktopTray.ts:345-354`) | done | `TrayAction::{ToggleWindow, ShowWindow}` (`core/shell/ports.rs`, 8). Deliberate difference (#1545): a click hides the window only when it is in front (focused, or it lost the focus at most `TRAY_FOCUS_GRACE`, 500 ms, before the click); a shown window behind others is raised instead. The menu's "Hide" row is `TrayAction::HideWindow` and always hides |
| Tray (4) | Tooltip: name, "… - Unread messages", "… - Unread messages: {count}" (`D/DesktopTray.ts:312-315`, `D/UnreadBadge.ts`, `D/MainI18n.ts`) | done | `core/shell/tray.rs` (8, 13) |
| Tray (5) | Icon variants: colour / white / black (Windows light task bar) × unread dot (`D/TrayIconImage.ts`) | done | `platform/tray/icon.rs` (20); the Windows task bar theme from the registry (22). Deviation (#1538): the white and black glyph is the logo's roll drawn in one colour (`packaging/logo/tray/mono-mark*.svg`), cropped and centred, not the original's luminance cut-out of the logo (a disc with a roll-shaped hole for Flaxative's logo); on Linux it has a 2 / 22 margin, not 16 / 22 |
| Tray (6) | "Use colored tray icon" (`DC/DesktopConfig.ts`, `coloredTrayIcon`) | done | Settings → Desktop (`ui/screens/settings/desktop.rs`, 38); screenshot `settings_desktop`. Deviation (#1538): on by default (the original's is off), stored as `tray_icon_colored` so that existing profiles, whose `colored_tray_icon = false` was only the old default, get it too |
| Tray (7) | Menu: Show / Hide {app} (`D/DesktopTray.ts:407-532`) | done | `core/shell/tray.rs` (8) |
| Tray (8) | Menu: Open settings | done | `TrayAction::OpenSettings` (8) |
| Tray (9) | Menu: Status ▸ Online, Idle, Do not disturb, Invisible | done | `TrayAction::SetStatus` (8), in the original's order; with several accounts it sets every account's status, a deviation (multi-instance spec §7, §16 Q2; Multi-instance 26; `docs/parity/multi-instance.md`) |
| Tray (10) | Menu: Accounts ▸ (two or more accounts) (`D/AccountMenu.ts`) | done | deviation (multi-instance spec §7, §15; plan decision 13; Multi-instance 28): `core/shell/tray.rs` `TrayModel.accounts`, shown also with one account (one of the three one-account entry points, spec §6.3): a radio row per account in rail order, the front one checked (`TrayAction::Account`), a separator, "Add an account" (`TrayAction::AddAccount`); test `tray_menu_has_an_accounts_submenu_on_each_backend` (`crates/flaxative-platform/tests/tray_menu.rs`); `docs/parity/multi-instance.md` |
| Tray (11) | Menu, in voice: Mute / Unmute microphone, Deafen / Undeafen, Disconnect from {channel} | done | `TrayAction::{ToggleMute, ToggleDeafen, DisconnectVoice}` (8) |
| Tray (12) | Menu: Turn on / off custom CSS | done | `TrayAction::TurnOffTheme`: "Turn off custom theme", only while one is worn. Partial: it is turned on again in Settings → Themes, not from the tray (18, Settings spec §6.3, #1241) |
| Tray (13) | Menu: Update {app} now, Check for updates | done | `TrayAction::{UpdateNow, CheckForUpdates}` (8) on the updater of Text chat 71–74; Advanced → Updates also has "Check for updates" |
| Tray (14) | Menu: Copy build info | done | `TrayAction::CopyBuildInfo` (8) |
| Tray (15) | Menu: Restart {app}, Quit {app} (5 s forced exit) | done | `TrayAction::{Restart, Quit}` (8); `ShellCommand::{Restart, Quit}` in `shell_rt` (33) with the shutdown limits of #754. Restart in voice comes back in the same channel, muted/deafened as before (#1261, `flaxative_core::rejoin`, as the update restart #784; screen share and camera not restored); the original saves a voice snapshot for any restart and offers "Reconnect" in a nagbar (`VoiceSessionRestoreSync.ts:79`, `DesktopTray.ts:419-427`) |

## Window

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Window (16) | Close hides when a tray is active and "Close to tray" is on (default on) (`D/Window.ts:321-327,853-867`) | done | `core/shell/window.rs` (Desktop shell 9), `ui/shell.rs` (`iced::daemon`, 32): hidden on Windows and X11, closed and reopened on Wayland (spec §4); spec §18 Q10 |
| Window (17) | Minimise hides when "Minimize to tray" is on (default off) (`D/Window.ts:329-332`) | done | `core/shell/window.rs` (9) |
| Window (18) | Start minimised: only with `--autostart` and "Start minimized" (`D/AutostartLaunch.ts`, `D/index.ts:590`) | done | `core/shell/window.rs` (9), `--autostart` (33); without a tray the window opens |
| Window (19) | Without a tray, a hidden window is revealed (`D/DesktopTray.ts:594-600`) | done | `core/shell/window.rs` (9) |
| Window (20) | State file: x, y, width, height, maximised; saved debounced 500 ms and on close (`D/Window.ts:130-307,795-856`) | done | `core/shell/window.rs` (`SAVE_DEBOUNCE`, 9); the position is not kept on Wayland (no global coordinates, spec §4) |
| Window (21) | "Remember size & position"; off deletes the state (`D/Window.ts:261,287`, `D/IpcHandlers.ts:396-398`) | done | `core/shell/window.rs` (9), Settings → Desktop (38) |
| Window (22) | Restore only when the bounds meet a display's work area inset by 32 px; maximised with oversize bounds → centred default (`D/Window.ts:189-277`) | done | `core/shell/window.rs` (9) on the displays of `platform/displays/` (23, 24) |
| Window (23) | Default 1280×800, minimum 800×600 (`DC/Constants.ts:41-44`) | done | default 1280×800 (`core/shell/window.rs`, 9); minimum 800×600 (`ui/app.rs`, `MIN_WINDOW_SIZE`, which a restored smaller size is opened at; #939) |
| Window (24) | `--fluxer-reset-window-state`, safe mode ignores the state (`D/DesktopDebugInfo.ts`, `D/index.ts:276-278`) | done | `--reset-window-state` (`apps/flaxative/src/config.rs`, 33); the native client has no safe mode |
| Window (25) | Custom title bar by default, "Use native title bar" (`D/Window.ts:473-476,606-666`) | done | #1500, Flaxative's own chrome on Windows and Linux (the original's in-app bar is Windows' and Linux's too; Charles: "look like Discord on Windows", then his screenshot of Discord's bar, 2026-11-27): `ui/widgets/title_bar.rs`, a 32 px bar (the original's `--native-titlebar-height`) in the darkest surface (`--background-primary`; Light `--background-tertiary`; divergence: the original's bar is `--background-secondary`), with Discord's layout: the channel history's back and forward arrows (Alt+←/Alt+→, dimmed where they lead nowhere) and the build's name and version as the window title has it ("Flaxative 2026.1127.532", the Preview build's "Flaxative Preview …"; divergence: the original shows its wordmark), the place centred in the window (a community's icon and name, a DM's picture and name, the home and "Direct Messages"), then the update button (the header's, moved; divergence: the original has its downloads button there), the inbox (the header's, moved), a separator and minimise, maximise/restore, close (the original's glyphs and labels; close in `--button-danger-fill` under the pointer); no help button (no help destination in the client). Narrow windows drop the version, then cut and drop the centre, never the buttons. Drag (on press and move, the centre included), double-click maximises, right click is the system's window menu (Wayland, Windows; X11 has none in winit), a 6 px resize band with 10 px corners (not maximised); fullscreen hides it. The switch is Appearance → Window "Use the system title bar" (off; on by default under tiling window managers), applied live (`window::toggle_decorations`); with it on, the update and inbox buttons stay in the channel header. Rounded window corners (Charles 2026-11-28, as Discord's window; a Flaxative addition, the original's frameless window is square): 10 px, transparent outside the curve, in the normal floating state under the client's bar (square maximised, in fullscreen, under the system's bar, on X11 without a compositing manager or under NVIDIA's driver, with `FLUXER_SQUARE_WINDOW=1`; tiled windows stay rounded, the toolkit does not report tiling), `ui/widgets/window_corners.rs`. Windows: opaque, shadow and rounded corners asked (DWM); the snap-layouts flyout on the maximise button does not open (Win+arrows do). Screenshots `title_bar`, `title_bar_maximized`, `title_bar_close_hovered`, `light_title_bar`, `title_bar_community`, `title_bar_update`, `title_bar_dm`, `title_bar_header`, `settings_appearance_window` |
| Window (26) | Fullscreen is not persisted (`D/Window.ts:164-170`) | done | `core/shell/window.rs` (9) |
| Window (27) | Reveal on first paint, 6 s / 10 s fallbacks (`D/MainWindowReveal.ts`) | not planned | a Chromium load artefact: the native window draws its first frame itself |
| Window (28) | Zoom in / out / reset (`D/Menu.ts:116-168`) | done | Appearance → App zoom level and the three keys (Settings 11, `flaxative-ui/src/keybinds.rs`): not over modals, settings or the switcher, as `ModalSuppression.ts`; screenshot `settings-appearance` |
| Window (29) | Voice popout windows, Quick CSS editor window (`D/Window.ts:1077-1101`) | later (13) | popouts need the multi-window shell this sub-project laid down (`iced::daemon`, 32); not shell behaviour. The Quick CSS editor window is theme files and sharing's (18, #1241); pop-out windows (Settings spec §4.2, #1236) |
| Window (30) | Quit: clean-ups with a 5 s limit, 15 s watchdog (`D/index.ts:663-730`) | done | `apps/flaxative` shutdown limits (#754) |

## Autostart, instance and links

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Autostart (31) | "Launch {productName} at login", launched with `--autostart` (`D/Autostart.ts`, `UserMessageDescriptors.ts`) | done | `core/shell/autostart.rs` (16), `platform/autostart/` (19), Settings → Desktop (38); screenshot `settings_desktop` |
| Autostart (32) | Windows: `HKCU\…\CurrentVersion\Run`, value named after the AUMID, target the Velopack stub (`D/Autostart.ts:117-149,497-517`, `N/win-shell/src/lib.rs`) | done | `platform/autostart/` (19); `packaging/windows/check-install.ps1` prints the value (42) |
| Autostart (33) | Linux: `$XDG_CONFIG_HOME/autostart/<id>.desktop`, `Exec` the AppImage path, repaired when stale (`D/Autostart.ts:270-381,579-656`, `D/LinuxLaunchPath.ts`) | done | `platform/autostart/` (19); an entry the desktop turned off (`Hidden=true`, `X-GNOME-Autostart-enabled=false`) is reported turned off by the system and left alone (#926) |
| Autostart (34) | Flatpak: Background portal (`D/Autostart.ts:438-470`, `N/linux-portals/src/background.rs`) | not planned | no Flatpak build |
| Autostart (35) | Enabled by default on first run (not portable, not Flatpak) (`feat/platform/utils/Autostart.ts:45-62`) | done | diverges: off by default, the switch in Settings → Desktop (spec §18 Q5: a nightly client that adds itself to login unasked is a surprise) |
| Instance (36) | Single-instance lock; the loser quits (`D/Bootstrap.ts:219-223`, `D/index.ts:374-376`) | done | `platform/single_instance/` (17): a Unix socket in `$XDG_RUNTIME_DIR`, a named mutex and pipe on Windows; current user only, messages of at most 4 KiB; on Windows the second launch sends only to a pipe whose server runs as the same user (owner SID, #896) |
| Instance (37) | Second instance: update flag → task → deep link → show the window (`D/DeepLinks.ts:223-242`, `D/ModuleBootHandoff.ts`) | done | `core/shell/instance.rs` (10), `InstanceServer` in `shell_rt` (33); the updater's relaunch hand-over (#754) |
| Links (38) | Scheme `fluxer`, registered with the OS (`DC/Constants.ts:11-16`, `D/DeepLinks.ts:145-147`, `D/LinuxDesktopEntry.ts`) | done | `platform/desktop_entry/` (18): `flaxative://` always, `fluxer://` when no other handler holds it, both accepted on the command line (spec §10.3, §18 Q4) |
| Links (39) | Validation: no instance-changing host or query key, forbidden characters, 1.5 s duplicate suppression (`D/DeepLinks.ts:15-138`) | done | `core/shell/links.rs` (`DUPLICATE_WINDOW`, 10) |
| Links (40) | Routes: `invite/<code>`, `users/<id>`, `channels/…`, settings paths (`DeepLinkUtils.ts:78-124`, `UserSettingsDeepLinks.ts`) | done | `core/shell/links.rs` (10); an invite opens the invite modal, never joins by itself; logged out, the last link waits for the login |
| Links (41) | Routes: `gift/<code>`, `theme/…` | later (18) | theme links; gift links are not applicable on this instance (Settings spec §4.3: no premium features); theme files and sharing (Settings spec §4.2, #1241) |
| Links (42) | `fluxer://handoff` browser sign-in (`D/BrowserHandoff.ts`, `D/DeepLinks.ts:102-115`) | done | `core/browser_signin.rs`, `ui/screens/login.rs` (#1534; spec `2026-12-02-fluxer-native-browser-signin-design.md`): "Sign in with your browser" under the login form and offered by the error of a second factor this client cannot answer (a passkey); the hand-off with the `code` return method, as the original uses when it is not the default `fluxer://` handler: the browser opens `<web app>/login?handoff=1&code=…&api=…`, the waiting card shows the code to check and the address to type it into, the session is collected by polling with the poll secret. Behaviour tests `flaxative-core/tests/browser_signin.rs`, `flaxative-ui/tests/browser_signin_view.rs`, runtime `apps/flaxative/tests/browser_signin_runtime.rs` (devserver). Screenshots `login_browser_waiting`, `login_passkey_error`. Partial: no `fluxer://handoff` return link (the deep-link method needs the `fluxer://` scheme, which the official app claims; the client polls instead, a link from outside is ignored), no separate "Signing in on another device?" step (the waiting card shows the code and the web address, which serves it) and no countdown |
| Links (43) | Linux desktop entry written to `~/.local/share/applications`, icons, `x-scheme-handler`, actions "Open settings", "New direct message" (`D/LinuxDesktopEntry.ts`) | done | `platform/desktop_entry/linux.rs` (18): `flaxative.desktop`, the hicolor icons, both schemes, `Actions=open-settings;new-dm;` (`--task open-settings`, `--task new-dm`: the friend picker, #942), a digest marker for user edits, `FLAXATIVE_DISABLE_DESKTOP_FILE=1` |
| Links (44) | Recent deep links in the jump list / recent documents (`D/DeepLinks.ts:253-260`) | not planned | of no use for chat links |

## Badge and notifications

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Badge (45) | Badge = mentions + pending friend requests; −1 (a dot) for unread when "Enable unread message badge" is on (`AppBadgeCount.ts`, `AppNotificationBadge.ts`) | done | `core/shell/badge.rs` (13) |
| Badge (46) | Windows: task bar overlay icon 1–9, "10 or more", dot (`D/WindowsBadge.ts`) | done | `platform/badge/` (24; the images in `platform/badge/image.rs`, 23) |
| Badge (47) | "Use dark taskbar badge" (Windows) (`DC/DesktopConfig.ts`, `DesktopSettingsTab.tsx:233-244`) | done | Settings → Desktop on Windows (38); screenshot `settings_desktop_windows` |
| Badge (48) | Linux: `app.setBadgeCount` (Unity launcher count) (`D/IpcHandlers.ts:181-190`) | done | `com.canonical.Unity.LauncherEntry` (`platform/badge/`, 23) |
| Badge (49) | The window flashes on a notification while unfocused; stops on focus (`D/IpcHandlers.ts:345-350,695-711`, `NotificationUtils.ts:352`, `useStopFlashFrameOnFocus.ts`) | done | `core/shell/badge.rs` (`WindowCommand::{Attention, StopAttention}`, 13), `ui/shell.rs` (32) |
| Badge (50) | Task bar progress for uploads (`D/IpcHandlers.ts:351-364`, `DesktopUploadProgressBridge.ts`) | later (20) | small, Windows-only value, untestable by agents (spec §15: COM code); the parity remainder (Settings spec §4.2, #1243) |
| Notifications (51) | Show, icon, click raises the window and goes to the message (`D/NotificationsIpc.ts`, `D/NotificationIcon.ts`) | done | Foundation 23, Daily use 27–28 |
| Notifications (52) | Click raises the window on Wayland (`D/NotificationsIpc.ts:175-183`) | done | the token reaches the client (`platform/notify/`, `Clicked::activation_token`) and `platform/activation.rs` raises a window with it (Desktop shell 4, 30). Partial: nothing hands the token of a click, a tray click or a second launch to `activation::activate` yet, so an open window behind others is not raised on Wayland (#941) |
| Notifications (53) | Sound allowed? (Windows quiet hours and presentation mode, Linux `Inhibited`, GNOME banners off) (`D/NotificationState.ts`) | done | `platform/notify/` state (23, 24), `ShellEvent::SoundAllowed` every second (33) |
| Notifications (54) | Toast click after the client quit (COM activator CLSID) (`DC/DesktopIdentity.ts:35-57`) | later (20) | needs a registered COM server; nobody is blocked; the parity remainder (Settings spec §4.2, #1243) |
| Notification settings (55) | "Enable desktop notifications" (`notifications_tab/Notifications.tsx`) | done | Foundation; Settings → Notifications (39); screenshot `settings_notifications` |
| Notification settings (56) | "Enable unread message badge" (default on) | done | Settings → Notifications (14, 39) |
| Notification settings (57) | "Push notification inactive timeout" (1–10 min, synced `afkTimeout`) (`PushSettings.tsx`) | done | `core/shell/notif_prefs.rs` (14), Settings → Notifications (39) |
| Notification settings (58) | Mention preference (synced `mention_flags`, read from `mention_reply_flags` first; fluxerapp/fluxer PR 4643) (`MentionPreferenceTab.tsx`) | done | `core/shell/notif_prefs.rs` (14), Settings → Notifications (39); the no-warning choices are two radios of their own, worded by this client |
| Notification settings (59) | Sounds: "Master volume" 0–200, "Disable all notification sounds" (`NotificationsTabSounds.tsx`, `feat/ui/state/Sound.ts`) | done | `core/shell/notif_prefs.rs` (14), Settings → Notifications (39); screenshot `settings_notifications_sounds_disabled` |
| Notification settings (60) | Sounds: per-sound switches | done | for the sounds the client plays (`NotificationSound::ALL`, 14, 39) |
| Notification settings (61) | Sounds: custom uploads, per-sound volume | done | device-local bounded custom audio and per-cue volume override (absolute, reset inherits master); individual preview uses effective cue gain, whole-pack audition uses master gain |
| Notification settings (62) | Text-to-speech notifications (`TextToSpeech.tsx`) | done | read aloud Task 15 (#1239, #928): "Enable /tts speech playback" (synced 49), the callout to Accessibility, "Automatic message narration"; `/tts` heard from every unmuted channel and queued (Charles, Q1, Q2); screenshot `settings_notifications_tts` |

## Global shortcuts and keybinds

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Shortcuts (63) | Global actions: toggle mute, toggle deafen (`DC/GlobalShortcutActions.ts`, `InputKeybind.ts:681-692`) | done | `ShortcutAction::{ToggleMute, ToggleDeafen}` (`core/shell/keybinds.rs`, 11), `shortcuts_rt` (34) |
| Shortcuts (64) | Global holds: push to talk, push to mute (`InputKeybind.ts:853-874`, `HoldSources.ts`) | done | `ShortcutAction::{PushToTalk, PushToMute}` (11, 12, 34); the KDE release debounce (60 ms, 28) |
| Shortcuts (65) | Global: toggle voice activity, disconnect from voice (`InputKeybind.ts:889-919`) | done | `ShortcutAction::{ToggleVoiceActivity, Disconnect}` (11, 34) |
| Shortcuts (66) | Global: push to talk (priority), voice activity priority (`InputKeybind.ts:862-883`) | later (20) | the client has no priority speaker; reserved (#938); the parity remainder (Settings spec §4.2, #1243) |
| Shortcuts (67) | Global: toggle camera (`InputKeybind.ts:898-901`) | done | `ShortcutAction::VoiceToggleCamera` (Camera 17): unbound, may be global, toggles without the preview; #938 stays open for rows 66 and 68 |
| Shortcuts (68) | Global: switch voice channel (`InputKeybind.ts:907-910`) | later (20) | what it switches between was not established (spec §16); reserved (#938); the parity remainder (Settings spec §4.2, #1243) |
| Shortcuts (69) | Global: open the account switcher (`AccountKeybindDefaults.ts`) | not planned | one account per client |
| Shortcuts (70) | In-app: answer (Ctrl+Enter) and decline (Escape) a call, soundboard (Ctrl+Shift+B), compact call view (Ctrl+Shift+V), Ctrl+Shift+M / D (`InputKeybind.ts:697-722`) | done | `ui/keybinds.rs` from the bindings (Desktop shell 35); from a text input too, as the original lets every voice key through (#907) |
| Shortcuts (71) | Key model: DOM `code`, layout key, modifiers, mouse buttons 3 and 4, modifier-only, both sides (`D/GlobalShortcutMatcher.ts`, `D/GlobalShortcutKeys.ts`, `KeybindRecorder.tsx`) | done | `core/shell/keybinds.rs` (`KeyCombo`, the matcher, 11), `platform/shortcuts/keys.rs` (25); no gamepad. Keys are never logged (spec §12) |
| Shortcuts (72) | Windows: low-level keyboard and mouse hooks, pass-through, watchdog (`N/windows-input-hook/src/lib.rs`) | done | `platform/shortcuts/hook_windows.rs` (26, spec §18 Q3); compiled and linted only, Charles's check in the acceptance |
| Shortcuts (73) | X11: XRecord, pass-through, pure X11 sessions only (`N/linux-input-hook/src/hook.rs`, `env.rs`) | done | `platform/shortcuts/xrecord.rs` (27) |
| Shortcuts (74) | Wayland: GlobalShortcuts portal, consent, `ConfigureShortcuts`, recovery (`D/LinuxGlobalShortcutsPortal.ts`, `N/linux-portals/src/global_shortcuts.rs`) | done | `platform/shortcuts/portal.rs` (`ashpd`, Desktop shell 3, 28) |
| Shortcuts (75) | Linux: direct input (evdev), opt-in, gated on the active logind session (`N/linux-evdev/src/linux.rs`, `logind.rs`) | done | `platform/shortcuts/evdev.rs` (29, spec §18 Q8); "Use direct input device access" (37); screenshot `system_shortcuts_direct_input` |
| Shortcuts (76) | Held shortcuts released on suspend, lock, portal screen lock (`D/GlobalShortcutsIpc.ts:156-170`, `N/linux-portals/src/session_monitor.rs`) | done | `SessionEvent` releases every hold (`core/shell/system_shortcuts.rs`, 12); the Windows hook reports lock and suspend (26); direct input stops while its logind session is inactive (29); XRecord and the portal come with a session monitor (`platform/shortcuts/session_linux.rs`, #940): logind's `LockedHint`, `Lock`/`Unlock` and `PrepareForSleep`, and the screen saver's `ActiveChanged` (`org.freedesktop` and `org.gnome`), tested against fakes on a private bus (`tests/shortcuts_session.rs`). The portal's own `Inhibit` monitor (`screensaver-active`) is not used: the screen saver's signal says the same |
| Shortcuts (77) | Hooks run only while something is bound or being recorded (`D/GlobalShortcutsEngine.ts:476-482`) | done | `core/shell/system_shortcuts.rs` (12), `shortcuts_rt` (34) |
| Shortcuts (78) | Launch options: `--fluxer-input-hook` (auto, off, evdev, native), portals off (`D/LaunchOptions.ts`) | done | `--input-hook` (auto, off, evdev, native) (`apps/flaxative/src/config.rs`, 34); `--debug-info` names the back end |
| Keybinds page (79) | Custom shortcuts: recorder, "Conflicts with …", per-action "Global shortcut" switch (`keybinds_tab/*`) | done | Settings → Keybinds (`ui/screens/settings/keybinds.rs`, 36), for the voice actions (rows 63–65, 70); screenshots `settings_keybinds`, `settings_keybinds_recording`, `settings_keybinds_conflict`; the bindings are kept in `settings.toml` `[keybinds]` (#925) |
| Keybinds page (80) | Rebinding every other command, "Disable built-in shortcuts" (`KeybindCommands.ts`) | later (19) | about 100 commands whose focus rules live in `ui/keybinds.rs` as a fixed table; not shell behaviour (#937); keyboard (Settings spec §4.2, #1242) |
| Keybinds page (81) | Sync across devices (`keybinds` in the account settings) (`InputKeybind.ts:964-989`) | later (19) | with row 80 (#937); keyboard (Settings spec §4.2, #1242) |
| Keybinds page (82) | Default shortcuts list; Ctrl+/ and Ctrl+Shift+H open it (`DefaultShortcutRow.tsx`, `KeybindCommands.ts:90`) | done | Settings → Keybinds (36), `ui/keybinds.rs` |
| Keybinds page (83) | "System-wide shortcuts" section: set up, states, where to change keys, Hyprland lines, direct input switch, GNOME hold warning (`SystemShortcutsSection.tsx`, `SystemShortcutRowHint.tsx`) | done | `ui/screens/settings/system_shortcuts.rs` (37); screenshots `system_shortcuts_not_set_up`, `system_shortcuts_bound_kde`, `system_shortcuts_hyprland`, `system_shortcuts_direct_input`, `system_shortcuts_unsupported` |
| Voice settings (84) | Push-to-talk notices ("only works while … is focused …") (`UserVoiceTab.tsx`, `SystemShortcutsSection.tsx:220-257`) | done | Settings → Voice & video (37); screenshot `voice_ptt_notice` |

## Companion apps, Windows and the rest

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Status API (85) | Server, protocol, settings section (`D/StatusApi.ts`, `DesktopStatusApiSection.tsx`) | done | `crates/flaxative-status-api` (Foundation, Voice) |
| Status API (86) | Payload: `selfVideo`, `selfStream`, local camera and stream applied at once, default-avatar URL (`DesktopVoiceStatusBridge.ts:65-144`, `IPC/DesktopBridgeTypes.ts:329-371`) | done | `core/shell/companion.rs` (15), the default-avatar route (31; #734), published by the runtime with the bundled avatars (#889) |
| Status API (87) | "The status API can't start because another program is using port {port}." (`DesktopStatusApiSection.tsx`) | done | the warning of the Companion apps section (40); screenshot `settings_companion_port_in_use`; the runtime feeds it the bind error (`shell_rt::status_port_loop`, #889) |
| Status API (88) | Control operations (mute, deafen, disconnect) for the MiraboxMixer bridge (not in the original) | done | ops in `crates/flaxative-status-api` (31), `companion_action` (15), "Let companion apps control your voice", off by default (40, spec §12, §18 Q7); screenshot `settings_companion_control`; the runtime applies the switch and the ops |
| Windows (89) | AUMID on the process and the Start-menu shortcut (`DC/DesktopIdentity.ts`, `D/WindowsShortcuts.ts`) | done | `Forked.Flaxative` on the process and both shortcuts (`xtask` `--aumid`, Desktop shell 42); `check-install.ps1` exits non-zero on a mismatch. Charles's check on Windows 11 is in the acceptance (#544) |
| Windows (90) | Shortcut repair on every launch (`D/WindowsShortcuts.ts:98-151`) | not planned | repairs Squirrel-era shortcuts; Velopack keeps its own |
| Windows (91) | Start-menu and Desktop shortcuts, install location shown (`D/WindowsShortcuts.ts:55-62`) | done | `--shortcuts Desktop,StartMenuRoot` (42, spec §18 Q9); the install location is in Settings since Text chat (#614: Charles's check in the acceptance) |
| Windows (92) | Jump list: Open settings, New direct message (`D/JumpList.ts`) | later (20) | COM code (`ICustomDestinationList`) agents cannot run; the same tasks are Linux desktop actions and tray rows; the parity remainder (Settings spec §4.2, #1243) |
| App menu (93) | Menu bar (hidden on the main window), macOS app and dock menus (`D/Menu.ts`, `D/DockMenu.ts`) | not planned | hidden on Windows and Linux; no macOS build |
| Other (94) | Troubleshooting: hardware acceleration switch, reset app data (`D/Troubleshooting.ts`, `advanced-hardware-acceleration`) | later (20) | the video widget needs wgpu; a software fallback is a renderer project (Settings spec D27); the parity remainder (Settings spec §4.2, #1243) |
| Other (95) | Source maps, Chromium switches, smooth scrolling, middle-click autoscroll, spellcheck, streamer-mode process detection, last route (`D/PreReadyChromium.ts`, `D/Spellcheck.ts`, `D/StreamerModeProcessDetection.ts`, `D/DesktopLastRoute.ts`) | not planned | the Chromium items have no native meaning (`desktop-source-maps` is `dropped`); streaming privacy and its process detection are built (Settings 21, 22, `usersettings.md` row 18), spellcheck is interface language and spellcheck's (17, #1240); the last route is done (#615) |
| Overlay (96) | In-game overlay: who is in the channel, who is talking (none in the original: "overlay" there is the task bar icon and in-app layers, `D/WindowsBadge.ts`, `D/StatusApi.ts:3`) | done | built by sub-project 11 (#705): its feature list, deferrals and platform matrix are `docs/parity/overlay.md`; the technique spike was Desktop shell 5, whose examples the overlay's back ends and `overlay_probe` replaced |

## Deferred beyond the inventory (spec §15)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Keybinds | Message keyboard mode (E, R, P, F, +, Alt+Enter), Shift+F10 | later (19) | a chat feature: it needs keyboard focus on message rows, which no shell work provides (`dailyuse.md`); keyboard (Settings spec §4.2, #1242) |
| Other | Portable mode (`.portable` marker) | later (20) | `Paths::under` exists; the marker, the updater's and autostart's behaviour in it need their own decisions; the parity remainder (Settings spec §4.2, #1243) |
| Other | Background portal (staying alive on GNOME without a tray) | later (20) | GNOME's "background apps" list could stand in for a tray; needs the portal's `SetStatus` and a design of its own; the parity remainder (Settings spec §4.2, #1243) |
| Window | Session restore protocol (`xdg-session-management`) | later (20) | would give position restore on KDE Wayland; winit 0.30 has no support; the parity remainder (Settings spec §4.2, #1243) |

## Divergences

- Window title (#760, deliberate): the original's document title is the product, then what is
  open (`Fluxer | #general | Forked`, `Fluxer | @ada`; `useFluxerDocumentTitle.ts`,
  `GuildChannelView.tsx`, `DMChannelView.tsx`), with no version. The native title puts what is
  open first and ends with the product and the build's version, so a task bar shows the channel
  and nightlies can be told apart: `#general | Forked — Flaxative 2026.1116.343`, a development
  build `… — Flaxative dev <commit>`, and `Flaxative 2026.1116.343` with nothing open
  (`flaxative_ui::app::window_title`). Not carried over: the unread prefix (`(3) ` mentions, `• `
  unread), the titles of the friends page, the members page and the logged-out screens.
- Autostart is off by default (row 35, spec §18 Q5).
- Links: `flaxative://` is the client's own scheme; `fluxer://` only when free (row 38, spec
  §18 Q4).
- Companion control operations are new (row 88), off by default.
- The settings tab of the desktop shell is "Desktop app" on every platform (deliberate,
  Charles, 2026-11-19). The original names it after the platform the client runs on
  (`getDesktopSettingsTabLabel` in `SettingsConstants.tsx`: "Windows app", "Linux app",
  "macOS app") to tell the desktop app's settings from the web app's; this client has no web
  version, so it keeps the original's fallback label, "Desktop app"
  (`SettingsTab::DesktopSettings` in `crates/flaxative-core/src/settings_tabs.rs`; screenshots
  `settings_desktop`, `settings_desktop_no_tray`, `settings_companion_control`,
  `settings_companion_port_in_use`).

## Platform matrix (spec §4)

What was checked where, per cell: **tested by CI harness** (a test of `cargo xtask ci` on the
Linux runner, or on the Windows runner where it says so, against a private D-Bus session bus, a
temporary directory, the in-memory registry or a fake back end; the decisions of `flaxative-core`
run on both), **checked by hand on <date, desktop>**, or **not checked**. No cell has been
checked by hand yet: Charles's checks are the acceptance's (`docs/acceptance/shell.md`,
Desktop shell 44, spec §18 Q12). Where a spike ran something in a private headless session
(never the desktop in use), the cell says so; that is not a check by hand. "n/a": the matrix
says the feature does not exist there. The in-game overlay's matrix is in
`docs/parity/overlay.md`.

| Feature | Windows 10/11 | X11 | KDE Wayland | GNOME Wayland | wlroots |
| --- | --- | --- | --- | --- | --- |
| Tray icon and menu | tested by CI harness (Windows runner: the back end is the system tray; the icon's ids, labels and appearance on every OS, `tray_windows.rs`); the icon itself not checked | tested by CI harness (SNI item, fake watcher and host on a private bus, `tray_session_bus.rs`) | tested by CI harness (as X11) | tested by CI harness (no host registered → no tray, close quits); with the AppIndicator extension as X11 | tested by CI harness (as X11; no host → as GNOME) |
| Close / minimise to tray | tested by CI harness (core rules); the hide itself not checked | tested by CI harness (core rules, daemon hide and show: `daemon_lifecycle.rs`; spike in headless Xvfb) | tested by CI harness (close and reopen; spike in headless KWin 6) | tested by CI harness (as KDE) | tested by CI harness (as KDE; spike in headless sway) |
| Start minimised | tested by CI harness (core) | tested by CI harness (core) | tested by CI harness (core) | tested by CI harness (core, with and without a tray) | tested by CI harness (core) |
| Raise (tray, notification, second launch) | not checked (`gain_focus`) | not checked (`gain_focus`) | not checked: the token is not used yet (#941); `activation.rs` opt-in only, spike in headless KWin 6.8 | not checked (#941) | not checked (#941); spike in headless sway 1.12 |
| Single instance | tested by CI harness (Windows runner: named mutex and pipe, `single_instance.rs`) | tested by CI harness (Unix socket in a temporary runtime directory) | tested by CI harness (as X11) | tested by CI harness (as X11) | tested by CI harness (as X11) |
| `fluxer://` links | tested by CI harness (in-memory registry, `desktop_entry.rs`) | tested by CI harness (temporary XDG directories, a fake `xdg-mime`) | tested by CI harness (as X11) | tested by CI harness (as X11) | tested by CI harness (as X11) |
| Autostart | tested by CI harness (Windows runner: the `Run` value in the in-memory registry, `autostart.rs`) | tested by CI harness (temporary `XDG_CONFIG_HOME`) | tested by CI harness (as X11) | tested by CI harness (as X11) | tested by CI harness (as X11); plain Sway's `exec` not checked |
| Global shortcuts: toggles | tested by CI harness (core matcher and state machine; the hook's pure parts); the hook itself not checked | tested by CI harness (record data parser, session check; a real XRecord stream only with `FLUXER_X11_TESTS=1`) | tested by CI harness (fake portal on a private bus, `portal_shortcuts_bus.rs`) | tested by CI harness (as KDE) | tested by CI harness (direct input state machine, logind gate on a private bus, `shortcuts_evdev.rs`; a real device only with `FLUXER_UINPUT_TESTS=1`); Hyprland's portal as KDE |
| Global shortcuts: push-to-talk | tested by CI harness (core holds and releases); the hook not checked | tested by CI harness (as toggles) | tested by CI harness (portal `Activated`/`Deactivated`, the 60 ms release debounce) | tested by CI harness (as KDE); GNOME's release behaviour not checked | tested by CI harness (direct input, as toggles) |
| Mouse side buttons | tested by CI harness (key tables, `shortcut_keys.rs`); the hook not checked | tested by CI harness (parser) | tested by CI harness (direct input only) | tested by CI harness (direct input only) | tested by CI harness (direct input only) |
| Elevated or anti-cheat-protected foreground window | not checked (documented, not worked around) | n/a | n/a | n/a | n/a |
| Window size, maximised | tested by CI harness (core restore rules) | tested by CI harness (core; spike in headless Xvfb) | tested by CI harness (core; spike in headless KWin 6) | tested by CI harness (core) | tested by CI harness (core; spike in headless sway) |
| Window position | tested by CI harness (core, against the displays); the Windows displays read not checked | tested by CI harness (core); the X11 `Moved` coordinates per window manager not checked | n/a (not possible; not stored, tested by CI harness) | n/a (as KDE) | n/a (as KDE) |
| Task bar badge | tested by CI harness (the overlay images on every OS, `badge_image.rs`); `ITaskbarList3` not checked | tested by CI harness (LauncherEntry signals on a private bus, `badge_session_bus.rs`) | tested by CI harness (as X11) | tested by CI harness (as X11, for Ubuntu Dock / Dash to Dock; vanilla GNOME has none) | n/a (the tray dot only, tested by CI harness) |
| Attention | tested by CI harness (core); the task bar flash not checked | tested by CI harness (core); the urgency hint not checked | tested by CI harness (core); the compositor's attention not checked | as KDE | as KDE |
| Sound allowed | tested by CI harness (core); `SHQueryUserNotificationState` not checked | tested by CI harness (fake notification server's `Inhibited` on a private bus, `notify_state_bus.rs`) | tested by CI harness (as X11) | tested by CI harness (`Inhibited` and `show-banners`) | tested by CI harness (as X11) |
