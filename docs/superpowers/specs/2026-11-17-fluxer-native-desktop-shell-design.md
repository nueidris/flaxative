# Fluxer Native — Desktop shell design (sub-project 6)

Date: 2026-11-17
Status: written by an orchestrator sub-agent under Charles's standing instruction to keep going
until the native client has parity with the original. **Not yet reviewed by Charles.** Choices
he may want to overrule are listed in §18; none of them blocks the build.

Inputs: program overview (sub-project 6), the Server administration design and plan (the model
for this document), the code on `origin/textchat` (0353d3c9), `docs/parity/README.md`
("Desktop shell"), `docs/parity/settings.toml` (owner 6), `docs/parity/{voice,dailyuse}.md`
(rows `later (6)`), issues #705, #734, #544, #614, #754, #89, #55 and the open issues about
notifications, and the original at **`~/src/fluxer-soundboard` (branch `main`, ba98441b4,
read-only)**. `~/src/fluxer` is a stale checkout and was not used.

Fork paths: `D/` = `fluxer_desktop/src/main/`, `DC/` = `fluxer_desktop/src/common/`,
`N/` = `fluxer_desktop/native/`, `feat/` = `fluxer_app/src/features/`,
`IPC/` = `packages/desktop_ipc/src/`. Line numbers, where given, are at ba98441b4 and
approximate (±2); an implementer re-reads the file before relying on a value. Strings quoted
here are the original's with `{productName}` = `Flaxative`; where a string is not quoted, the
task copies it from the file named.

Platform facts come from the sources listed in §19. A fact marked *(unverified)* could not be
confirmed in a primary source or on a machine and is repeated in §16.

## 1. Goal

The client behaves like a desktop application and not like a window: it lives in the tray, it
starts with the session, a second launch finds the first, the voice keys work while a game has
the focus, the task bar says when something is waiting, and the window comes back where it was.

The inventory (§3) holds 96 items. 65 are built here; the in-game overlay (#705), which the
original does not have, is specified in outline as its own sub-project (**11, "In-game
overlay"**, §14) and gets one feasibility spike in this plan, because its technique decides
nothing else here and its size (three windowing back ends and a renderer) would add about a
third to this sub-project (§18 Q1).

Built here, in priority order:

1. **Global shortcuts**: push-to-talk, push-to-mute, toggle mute, toggle deafen, toggle voice
   activity and disconnect work while another application has the focus, on Windows, X11 and
   — as far as each desktop lets them — Wayland; a Keybinds page to set them; the in-window
   voice keys that are still missing (Ctrl+Shift+M / D / B / V, Ctrl+Enter and Escape on a
   call). Closes #89.
2. **Tray**: icon with the unread dot, the original's menu (show/hide, settings, status, mute,
   deafen, disconnect, updates, restart, quit), close to tray, minimise to tray, start
   minimised.
3. **Single instance and links**: a second launch raises the first and hands it its
   arguments; `fluxer://` links (invites, users, channels, settings) open in the client; the
   updater's lock and relaunch fit in (#754).
4. **Autostart** at login, on Windows and Linux.
5. **Window state**: size, position and maximised restored where the platform allows.
6. **Badge and attention**: task bar badge (Windows overlay icon, Linux launcher count), the
   window asks for attention on a notification.
7. **Notification settings** that are still missing: unread badge, inactive timeout, mention
   preference, sounds (master volume, mute all).
8. **Companion apps**: the status API payload gaps (#734) and the control operations the
   MiraboxMixer bridge needs (program overview, "Fork additions").
9. **Windows identity**: shortcuts and AppUserModelID checked on hardware (#544), install
   location and shortcuts (#614).

### Non-goals

- The in-game overlay itself (sub-project 11; §14 says what it will be).
- Rebinding every in-app command, keybind sync across devices, gamepad buttons, message
  keyboard mode (§15).
- Multi-account (the tray's "Accounts" submenu, the account switcher shortcut): the client
  has one account.
- macOS (program overview). The original's macOS-only items are listed as not planned.
- Flatpak and Snap packaging: the client ships as an AppImage and a Velopack install.

## 2. Acceptance

Charles's live checklist (`docs/acceptance/shell.md`, written by the last task) has one
section per OS and desktop. In short, on each of Windows 11, KDE Plasma 6 (Wayland), KDE or
another desktop on X11, GNOME (Wayland, with and without the AppIndicator extension) and one
wlroots compositor:

1. Close the window: the client stays in the tray (where there is one), voice keeps running;
   the tray icon brings the window back; "Quit Flaxative" ends it.
2. Start it twice: the second start raises the first and exits with status 0.
3. Open `fluxer://invite/<code>` from a browser: the invite modal opens in the running client.
4. Turn on "Launch Flaxative at login", log out and in: it starts, minimised if asked.
5. In a game with the focus: hold the push-to-talk key and talk; toggle mute and deafen; the
   companion payload and the tray menu follow.
6. Receive a mention while the window is hidden: the tray shows the dot, the task bar the
   count, the window asks for attention; reading it clears all three.
7. Move and resize the window, quit, start: it is where it was (size only on Wayland).
8. A Stream Dock plugin reads `selfStream` while sharing and can mute through the API when
   control is allowed.

The automated acceptance (devserver, no display) is in the plan's last task.

## 3. What the original does (inventory)

Status legend: **In** built by this sub-project; **Done** already built (where); **11** the
overlay sub-project; **7** left to the long tail, with the reason; **NP** not planned, with
the reason.

| # | Area | Item | Original (file) | Status |
|---|---|---|---|---|
| 1 | Tray | Tray icon, created after the main window, only when "Show tray icon" is on | `D/DesktopTray.ts`, `D/index.ts` | In |
| 2 | Tray | Linux: one tray per process, toggling needs a restart | `D/DesktopTray.ts:561-632`, `feat/user/components/modals/tabs/DesktopSettingsTab.tsx` | In (no restart needed: the item is registered and unregistered on the bus) |
| 3 | Tray | Click toggles the window, double click shows it | `D/DesktopTray.ts:345-354` | In |
| 4 | Tray | Tooltip: name, "… - Unread messages", "… - Unread messages: {count}" | `D/DesktopTray.ts:312-315`, `D/UnreadBadge.ts`, `D/MainI18n.ts` | In |
| 5 | Tray | Icon variants: colour / white / black (Windows light task bar) × unread dot | `D/TrayIconImage.ts` | In |
| 6 | Tray | "Use colored tray icon" | `DC/DesktopConfig.ts` (`coloredTrayIcon`) | In |
| 7 | Tray | Menu: Show / Hide {app} | `D/DesktopTray.ts:407-532` | In |
| 8 | Tray | Menu: Open settings | same | In |
| 9 | Tray | Menu: Status ▸ Online, Idle, Do not disturb, Invisible | same | In |
| 10 | Tray | Menu: Accounts ▸ (two or more accounts) | same, `D/AccountMenu.ts` | NP — one account per client |
| 11 | Tray | Menu, in voice: Mute / Unmute microphone, Deafen / Undeafen, Disconnect from {channel} | same | In |
| 12 | Tray | Menu: Turn on / off custom CSS | same | 7 — custom themes are sub-project 7; "Turn off custom theme" is in the menu while one is worn (Settings spec §6.3) |
| 13 | Tray | Menu: Update {app} now, Check for updates | same | In (the updater exists: Text chat 71–74) |
| 14 | Tray | Menu: Copy build info | same | In |
| 15 | Tray | Menu: Restart {app}, Quit {app} (5 s forced exit) | same | In |
| 16 | Window | Close hides when a tray is active and "Close to tray" is on (default on) | `D/Window.ts:321-327,853-867` | In |
| 17 | Window | Minimise hides when "Minimize to tray" is on (default off) | `D/Window.ts:329-332` | In |
| 18 | Window | Start minimised: only with `--autostart` and "Start minimized" | `D/AutostartLaunch.ts`, `D/index.ts:590` | In |
| 19 | Window | Without a tray, a hidden window is revealed | `D/DesktopTray.ts:594-600` | In |
| 20 | Window | State file: x, y, width, height, maximised; saved debounced 500 ms and on close | `D/Window.ts:130-307,795-856` | In (position not on Wayland, §4) |
| 21 | Window | "Remember size & position"; off deletes the state | `D/Window.ts:261,287`, `D/IpcHandlers.ts:396-398` | In |
| 22 | Window | Restore only when the bounds meet a display's work area inset by 32 px; maximised with oversize bounds → centred default | `D/Window.ts:189-277` | In |
| 23 | Window | Default 1280×800, minimum 800×600 | `DC/Constants.ts:41-44` | Done (Foundation; the native default is 1280×720: this task sets 800) |
| 24 | Window | `--fluxer-reset-window-state`, safe mode ignores the state | `D/DesktopDebugInfo.ts`, `D/index.ts:276-278` | In (`--reset-window-state`) |
| 25 | Window | Custom title bar by default, "Use native title bar" | `D/Window.ts:473-476,606-666` | 7 — the native client draws the system's decorations; a custom title bar is an appearance item and needs client-side resize and drag on three windowing systems |
| 26 | Window | Fullscreen is not persisted | `D/Window.ts:164-170` | In (same) |
| 27 | Window | Reveal on first paint, 6 s / 10 s fallbacks | `D/MainWindowReveal.ts` | NP — a Chromium load artefact |
| 28 | Window | Zoom in / out / reset | `D/Menu.ts:116-168` | 7 — appearance (`dailyuse.md` "Zoom, theme and custom-CSS keys") |
| 29 | Window | Voice popout windows, Quick CSS editor window | `D/Window.ts:1077-1101` | 7 — popouts need the multi-window shell this sub-project lays down; not shell behaviour |
| 30 | Window | Quit: clean-ups with a 5 s limit, 15 s watchdog | `D/index.ts:663-730` | Done (`apps/fluxer` shutdown limits, #754) |
| 31 | Autostart | "Launch {productName} at login", launched with `--autostart` | `D/Autostart.ts`, `feat/user/utils/UserMessageDescriptors.ts` | In |
| 32 | Autostart | Windows: `HKCU\…\CurrentVersion\Run`, value named after the AUMID, target the Velopack stub | `D/Autostart.ts:117-149,497-517`, `N/win-shell/src/lib.rs` | In |
| 33 | Autostart | Linux: `$XDG_CONFIG_HOME/autostart/<id>.desktop`, `Exec` the AppImage path, repaired when stale | `D/Autostart.ts:270-381,579-656`, `D/LinuxLaunchPath.ts` | In |
| 34 | Autostart | Flatpak: Background portal | `D/Autostart.ts:438-470`, `N/linux-portals/src/background.rs` | NP — no Flatpak build |
| 35 | Autostart | Enabled by default on first run (not portable, not Flatpak) | `feat/platform/utils/Autostart.ts:45-62` | In, **diverges**: off by default (§18 Q5) |
| 36 | Instance | Single-instance lock; the loser quits | `D/Bootstrap.ts:219-223`, `D/index.ts:374-376` | In |
| 37 | Instance | Second instance: update flag → task → deep link → show the window | `D/DeepLinks.ts:223-242`, `D/ModuleBootHandoff.ts` | In |
| 38 | Links | Scheme `fluxer`, registered with the OS | `DC/Constants.ts:11-16`, `D/DeepLinks.ts:145-147`, `D/LinuxDesktopEntry.ts` | In (§10.3: `flaxative` always, `fluxer` when free) |
| 39 | Links | Validation: no instance-changing host or query key, forbidden characters, 1.5 s duplicate suppression | `D/DeepLinks.ts:15-138` | In |
| 40 | Links | Routes: `invite/<code>`, `users/<id>`, `channels/…`, settings paths | `feat/navigation/utils/DeepLinkUtils.ts:78-124`, `feat/user/components/settings_utils/UserSettingsDeepLinks.ts` | In |
| 41 | Links | Routes: `gift/<code>`, `theme/…` | same | 7 — gifts and themes are sub-project 7 |
| 42 | Links | `fluxer://handoff` browser sign-in | `D/BrowserHandoff.ts`, `D/DeepLinks.ts:102-115` | 7 — a login method; the client logs in with password and TOTP |
| 43 | Links | Linux desktop entry written to `~/.local/share/applications`, icons, `x-scheme-handler`, actions "Open settings", "New direct message" | `D/LinuxDesktopEntry.ts` | In |
| 44 | Links | Recent deep links in the jump list / recent documents | `D/DeepLinks.ts:253-260` | NP — of no use for chat links |
| 45 | Badge | Badge = mentions + pending friend requests; −1 (a dot) for unread when "Enable unread message badge" is on | `feat/app/components/AppBadgeCount.ts`, `AppNotificationBadge.ts` | In |
| 46 | Badge | Windows: task bar overlay icon 1–9, "10 or more", dot | `D/WindowsBadge.ts` | In |
| 47 | Badge | "Use dark taskbar badge" (Windows) | `DC/DesktopConfig.ts`, `DesktopSettingsTab.tsx:233-244` | In |
| 48 | Badge | Linux: `app.setBadgeCount` (Unity launcher count) | `D/IpcHandlers.ts:181-190` | In |
| 49 | Badge | The window flashes on a notification while unfocused; stops on focus | `D/IpcHandlers.ts:345-350,695-711`, `feat/notification/utils/NotificationUtils.ts:352`, `feat/window/hooks/useStopFlashFrameOnFocus.ts` | In |
| 50 | Badge | Task bar progress for uploads | `D/IpcHandlers.ts:351-364`, `feat/platform/utils/DesktopUploadProgressBridge.ts` | 7 — small, Windows-only value, untestable by agents |
| 51 | Notifications | Show, icon, click raises the window and goes to the message | `D/NotificationsIpc.ts`, `D/NotificationIcon.ts` | Done (Foundation 23, Daily use 27–28) |
| 52 | Notifications | Click raises the window on Wayland | `D/NotificationsIpc.ts:175-183` | In (§10.2: the activation token; today the raise is a no-op on Wayland) |
| 53 | Notifications | Sound allowed? (Windows quiet hours and presentation mode, Linux `Inhibited`, GNOME banners off) | `D/NotificationState.ts` | In |
| 54 | Notifications | Toast click after the client quit (COM activator CLSID) | `DC/DesktopIdentity.ts:35-57` | 7 — needs a registered COM server; nobody is blocked |
| 55 | Notif. settings | "Enable desktop notifications" | `feat/user/components/modals/tabs/notifications_tab/Notifications.tsx` | Done (Foundation) |
| 56 | Notif. settings | "Enable unread message badge" (default on) | same, `feat/ui/state/Notification.ts` | In |
| 57 | Notif. settings | "Push notification inactive timeout" (1–10 min, synced `afkTimeout`) | `notifications_tab/PushSettings.tsx` | In |
| 58 | Notif. settings | Mention preference (synced `mention_flags`) | `notifications_tab/MentionPreferenceTab.tsx` | In |
| 59 | Notif. settings | Sounds: "Master volume" 0–200, "Disable all notification sounds" | `notifications_tab/NotificationsTabSounds.tsx`, `feat/ui/state/Sound.ts` | In |
| 60 | Notif. settings | Sounds: per-sound switches | same | In (for the sounds the client plays) |
| 61 | Notif. settings | Sounds: custom uploads, per-sound volume | same | 7 — needs the sound upload and trim pipeline of sub-project 10 |
| 62 | Notif. settings | Text-to-speech notifications | `notifications_tab/TextToSpeech.tsx` | 7 — with Kokoro TTS (program overview) |
| 63 | Shortcuts | Global actions: toggle mute, toggle deafen | `DC/GlobalShortcutActions.ts`, `feat/input/state/InputKeybind.ts:681-692` | In |
| 64 | Shortcuts | Global holds: push to talk, push to mute | same `:853-874`, `feat/input/state/HoldSources.ts` | In |
| 65 | Shortcuts | Global: toggle voice activity, disconnect from voice | same `:889-919` | In |
| 66 | Shortcuts | Global: push to talk (priority), voice activity priority | same `:862-883` | 7 — the client has no priority speaker |
| 67 | Shortcuts | Global: toggle camera | same `:898-901` | 7 — camera is sub-project 5, not built; the action is reserved |
| 68 | Shortcuts | Global: switch voice channel | same `:907-910` | 7 — what it switches between was not established (§16) |
| 69 | Shortcuts | Global: open the account switcher | `feat/input/state/input_keybind/AccountKeybindDefaults.ts` | NP — one account |
| 70 | Shortcuts | In-app: answer (Ctrl+Enter) and decline (Escape) a call, soundboard (Ctrl+Shift+B), compact call view (Ctrl+Shift+V), Ctrl+Shift+M / D | `InputKeybind.ts:697-722` | In |
| 71 | Shortcuts | Key model: DOM `code`, layout key, modifiers, mouse buttons 3 and 4, modifier-only, both sides | `D/GlobalShortcutMatcher.ts`, `D/GlobalShortcutKeys.ts`, `feat/input/components/KeybindRecorder.tsx` | In (no gamepad) |
| 72 | Shortcuts | Windows: low-level keyboard and mouse hooks, pass-through, watchdog | `N/windows-input-hook/src/lib.rs` | In |
| 73 | Shortcuts | X11: XRecord, pass-through, pure X11 sessions only | `N/linux-input-hook/src/hook.rs`, `env.rs` | In |
| 74 | Shortcuts | Wayland: GlobalShortcuts portal, consent, `ConfigureShortcuts`, recovery | `D/LinuxGlobalShortcutsPortal.ts`, `N/linux-portals/src/global_shortcuts.rs` | In |
| 75 | Shortcuts | Linux: direct input (evdev), opt-in, gated on the active logind session | `N/linux-evdev/src/linux.rs`, `logind.rs` | In |
| 76 | Shortcuts | Held shortcuts released on suspend, lock, portal screen lock | `D/GlobalShortcutsIpc.ts:156-170`, `N/linux-portals/src/session_monitor.rs` | In |
| 77 | Shortcuts | Hooks run only while something is bound or being recorded | `D/GlobalShortcutsEngine.ts:476-482` | In |
| 78 | Shortcuts | Launch options: `--fluxer-input-hook=auto\|off\|evdev\|native`, portals off | `D/LaunchOptions.ts` | In (`--input-hook`) |
| 79 | Keybinds page | Custom shortcuts: recorder, "Conflicts with …", per-action "Global shortcut" switch | `feat/user/components/modals/tabs/keybinds_tab/*` | In — for the voice actions (rows 63–65, 70) |
| 80 | Keybinds page | Rebinding every other command, "Disable built-in shortcuts" | same, `feat/input/state/input_keybind/KeybindCommands.ts` | 7 — about 100 commands whose focus rules live in `fluxer-ui/src/keybinds.rs` as a fixed table; not shell behaviour |
| 81 | Keybinds page | Sync across devices (`keybinds` in the account settings) | `InputKeybind.ts:964-989` | 7 — with row 80 |
| 82 | Keybinds page | Default shortcuts list; Ctrl+/ and Ctrl+Shift+H open it | `keybinds_tab/DefaultShortcutRow.tsx`, `KeybindCommands.ts:90` | In |
| 83 | Keybinds page | "System-wide shortcuts" section: set up, states, where to change keys, Hyprland lines, direct input switch, GNOME hold warning | `feat/user/components/modals/tabs/components/SystemShortcutsSection.tsx`, `keybinds_tab/SystemShortcutRowHint.tsx` | In |
| 84 | Voice settings | Push-to-talk notices ("only works while … is focused …") | `feat/user/components/modals/tabs/UserVoiceTab.tsx`, `SystemShortcutsSection.tsx:220-257` | In |
| 85 | Status API | Server, protocol, settings section | `D/StatusApi.ts`, `feat/user/components/modals/tabs/DesktopStatusApiSection.tsx` | Done (Foundation, Voice) |
| 86 | Status API | Payload: `selfVideo`, `selfStream`, local camera and stream applied at once, default-avatar URL | `feat/platform/utils/DesktopVoiceStatusBridge.ts:65-144`, `IPC/DesktopBridgeTypes.ts:329-371` | In (#734) |
| 87 | Status API | "The status API can't start because another program is using port {port}." | `DesktopStatusApiSection.tsx` | In |
| 88 | Status API | Control operations (mute, deafen, disconnect) for the MiraboxMixer bridge | not in the original (the bridge uses Chromium remote debugging; program overview) | In, off by default (§12, §18 Q7) |
| 89 | Windows | AUMID on the process and the Start-menu shortcut | `DC/DesktopIdentity.ts`, `D/WindowsShortcuts.ts` | In — `xtask` already passes `--aumid`; checked on hardware here (#544) |
| 90 | Windows | Shortcut repair on every launch | `D/WindowsShortcuts.ts:98-151` | NP — repairs Squirrel-era shortcuts; Velopack keeps its own |
| 91 | Windows | Start-menu and Desktop shortcuts, install location shown | `D/WindowsShortcuts.ts:55-62` | In (#614: Desktop shortcut added; the location is in Settings since Text chat) |
| 92 | Windows | Jump list: Open settings, New direct message | `D/JumpList.ts` | 7 — COM code (`ICustomDestinationList`) agents cannot run; the same tasks exist as Linux desktop actions and tray rows |
| 93 | App menu | Menu bar (hidden on the main window), macOS app and dock menus | `D/Menu.ts`, `D/DockMenu.ts` | NP — hidden on Windows and Linux; macOS |
| 94 | Other | Troubleshooting: hardware acceleration switch, reset app data | `D/Troubleshooting.ts`, parity id `advanced-hardware-acceleration` | 7 — the video widget needs wgpu; a software fallback is a renderer project |
| 95 | Other | Source maps, Chromium switches, smooth scrolling, middle-click autoscroll, spellcheck, streamer-mode process detection, last route | `D/PreReadyChromium.ts`, `D/Spellcheck.ts`, `D/StreamerModeProcessDetection.ts`, `D/DesktopLastRoute.ts` | NP for the Chromium items (`desktop-source-maps` → `dropped`); spellcheck and streamer mode 7; last route Done (#615) |
| 96 | Overlay | In-game overlay: who is in the channel, who is talking | none — "overlay" in the original is the task bar icon and in-app layers only (`D/WindowsBadge.ts`, `D/StatusApi.ts:3`) | 11 (#705; spike here) |

Counts: **In 65, Done 5, 11: 1, 7: 17, NP 8** (96). Row 95 is counted once, as not planned.

## 4. Platform matrix

"KDE" is Plasma 6 on Wayland, "GNOME" is GNOME 48 or later on Wayland, "wlroots" is Sway;
Hyprland, niri and COSMIC are named where they differ. X11 is any desktop on X11.

| Feature | Windows 10/11 | X11 | KDE Wayland | GNOME Wayland | wlroots |
|---|---|---|---|---|---|
| Tray icon and menu | `Shell_NotifyIcon` (`tray-icon`, own message thread) | StatusNotifierItem on the session bus; needs an SNI host (Plasma, most panels; bare WMs need one) | SNI, native | SNI **only with the AppIndicator extension** (default on Ubuntu, absent on Fedora and vanilla GNOME). Fallback: no tray; close quits, the Desktop settings say why | SNI when the bar has a tray (waybar); else as GNOME |
| Close / minimise to tray | hide the window | hide the window | close the window, reopen it (a Wayland window cannot be hidden: winit `set_visible` does nothing) | as KDE when there is a tray | as KDE |
| Start minimised | no window opened | same | same | same, only with a tray | same |
| Raise (tray, notification, second launch) | `gain_focus` | `gain_focus` | xdg-activation with the token of the click or the second launch (§10.2); fallback: attention request | as KDE | as KDE |
| Single instance | named mutex + named pipe | Unix socket in `$XDG_RUNTIME_DIR` | same | same | same |
| `fluxer://` links | `HKCU\Software\Classes` | desktop entry `x-scheme-handler` | same | same | same |
| Autostart | `Run` key | XDG autostart file | same | same | same; a compositor without XDG autostart support (plain Sway) needs `exec` in its config — the settings say so *(unverified per compositor)* |
| Global shortcuts: toggles | low-level hook | XRecord | portal (dialog; keys chosen in System Settings) | portal (GNOME 48+) | **no portal** (xdg-desktop-portal-wlr has none; COSMIC neither): direct input if the user allows it, else focused only. Hyprland: portal, bound in `hyprland.conf` |
| Global shortcuts: push-to-talk | hook, press and release | XRecord, press and release | portal `Activated`/`Deactivated`; KDE bug 484525 releases a held shortcut when another key is tapped → a 60 ms release debounce, direct input recommended | portal; a single key without modifiers (the original's warning) | direct input or focused only |
| Mouse side buttons | yes | yes | direct input only | direct input only | direct input only |
| Elevated or anti-cheat-protected foreground window | keys not seen unless the client is elevated too (UIPI) — documented, not worked around | — | — | — | — |
| Window size, maximised | restored | restored | restored | restored | restored |
| Window position | restored, checked against the displays | restored, checked | **not possible** (no global coordinates on Wayland) | not possible | not possible |
| Task bar badge | overlay icon (`ITaskbarList3`) | `com.canonical.Unity.LauncherEntry` (Plasma task manager, Dash to Dock) | same | Ubuntu Dock / Dash to Dock only; vanilla GNOME has no badge | none (the tray dot only) |
| Attention | task bar flash | urgency hint | xdg-activation attention | same | same |
| Sound allowed | `SHQueryUserNotificationState` | notification server `Inhibited` | same | same + `show-banners` | `Inhibited` where the daemon has it |
| Overlay (sub-project 11) | layered click-through topmost window; not over exclusive fullscreen | override-redirect ARGB window; needs a compositor | layer-shell, overlay layer | **no layer-shell in Mutter**: X11 window through XWayland over XWayland games *(unverified)*, else none | layer-shell |

## 5. Architecture

Same shape as every sub-project: `fluxer-core` decides in pure reducers and selectors,
`fluxer-platform` talks to the OS one module per concern with one file per OS,
`fluxer-ui` draws and emits actions, `apps/fluxer` wires and executes.

```
 OS (tray host, hooks, portal, second launch) ──▶ fluxer-platform::{tray, shortcuts,
        ▲                                          single_instance, autostart, badge, …}
        │ Effect::Shell(ShellCommand)                    │ ShellEvent (typed, no key text)
        │                                                ▼
 apps/fluxer::{shell_rt, shortcuts_rt} ◀── Effects ── fluxer-core::shell::{tray, window,
        │                                              instance, links, autostart, badge,
        │ WindowCommand                                keybinds, system_shortcuts}
        ▼                                                ▲
 fluxer-ui (daemon: opens, hides, closes the window) ────┘ UserAction::Shell(..), WindowEvent
```

### 5.1 Core (`fluxer-core::shell`)

One module, one file per area, one state value `app.shell`, one settings value
`LocalSettings::shell` (boxed, like the others).

- `shell::settings` — `ShellSettings { show_tray_icon, colored_tray_icon, dark_taskbar_badge,
  minimize_to_tray, close_to_tray, start_minimized, remember_window_state, autostart,
  unread_badge, input_hook: InputHookMode, direct_input, portal_consent, status_api_control }`
  with the original's defaults (`DC/DesktopConfig.ts:110-128`) except `autostart` (§18 Q5)
  and `colored_tray_icon` (on, stored as `tray_icon_colored`, #1538),
  and its rule that without the tray icon the three tray behaviours are off (`:424-428`).
- `shell::tray` — `tray_model(app) -> TrayModel { tooltip, indicator, appearance, menu:
  Vec<TrayItem> }`, a pure selector; `TrayAction` (the original's `tray-action` values that
  apply) reduced to existing actions (`ToggleSelfMute`, `ToggleSelfDeaf`, `LeaveVoice`, the
  status setter, `UpdateCommand`).
- `shell::window` — what a close or a minimise request does (`Hide`, `Close`, `Quit`) given
  the settings and `TrayAvailability`; whether the first window opens; `restore(saved,
  displays) -> WindowPlacement` with the original's validation; the debounced save.
- `shell::instance` — `InstanceMessage { Activate { token }, OpenUrl(String), Task(ShellTask),
  UpdateRelaunch }` and what the running instance does with each.
- `shell::links` — `parse(url) -> Result<DeepLink, LinkError>`: the original's validation
  (§10.3) and routes, to existing actions (`OpenInvite`, `OpenProfile`, `SelectChannel`,
  `JumpToMessage`, `OpenSettings(tab)`).
- `shell::autostart` — desired against actual (`AutostartState::{Off, On, Stale,
  DisabledBySystem, Unavailable(reason)}`), and the commands that reconcile them.
- `shell::badge` — `computeAppBadge` as the original, the attention request on a
  notification, and whether a sound may play.
- `shell::keybinds` — `ShortcutAction` (the registry of §8.1), `KeyCombo`, the matcher
  (press, release, holds), conflicts, which holds are armed for the transmit mode, and the
  hold sources that feed `voice::transmit`. The existing `VoiceSettings::ptt_key` becomes the
  first custom binding of `PushToTalk` (migrated on load, kept in sync for one release).
- `shell::system_shortcuts` — back-end choice, the portal's consent and state machine, the
  notices and their strings.

New `UserAction::Shell(ShellAction)`, `CoreEvent::Shell(ShellEvent)`,
`Effect::Shell(ShellCommand)`; `WindowCommand` gains `Show`, `Hide`, `Close`, `Attention`,
`StopAttention`, `Quit`, `Activate(token)`; the existing `Raise` keeps its shape.

### 5.2 Platform (`fluxer-platform`)

Each module has a trait, a `system_…()` constructor, a file per OS and a fake for tests; the
runtime depends on the trait only.

| Module | Trait / entry | Windows | Linux |
|---|---|---|---|
| `tray` | `Tray::{set(&TrayModel), remove()}`, events `TrayEvent::{Activate { token }, Item(TrayAction)}`; `tray::icon` renders the variants | `tray-icon` on a thread with a message loop (dependency for Windows only) | StatusNotifierItem + dbusmenu on the session bus (`ksni`, or the client's own over zbus 6: Task 2 decides); `TrayAvailability` from the watcher and host |
| `single_instance` | `acquire(scope)` → `Primary(Listener)` or `Secondary(Sender)` | named mutex, named pipe (first instance only, remote clients rejected, DACL: the user) | lock file + Unix socket in `$XDG_RUNTIME_DIR/flaxative/` (0700 / 0600, peer uid checked) |
| `desktop_entry` | `install(&Launch) -> Outcome`, `url_scheme::register` | `HKCU\Software\Classes\<scheme>` | `~/.local/share/applications/flaxative.desktop`, hicolor icons, `xdg-mime` |
| `autostart` | `Autostart::{state(), enable(&Launch), disable()}` | `Run` value; `StartupApproved` read only | `~/.config/autostart/flaxative.desktop` |
| `badge` | `Badge::set(BadgeState)` | overlay icon on the window (`ITaskbarList3`), drawn at run time | `com.canonical.Unity.LauncherEntry` signal |
| `displays` | `displays() -> Vec<Rect>` (work areas) | `EnumDisplayMonitors` | X11 RandR; empty on Wayland |
| `notify::state` | `sound_allowed() -> bool` | `SHQueryUserNotificationState` | `Inhibited` property; GNOME `show-banners` |
| `shortcuts` | `ShortcutBackend::{start(sink), set_bindings, capture(on), stop}`; `keys` (code tables) | `hook_windows` | `xrecord`, `portal`, `evdev` |
| `activation` | `activate(window_handle, token)` | — | Wayland `xdg_activation_v1` (Task 4) |

The fork's input crates are **ported, not linked**, as Screen share did (its spec §3.7): all
four are napi addons (`napi` and `napi_build::setup()` unconditional), and three keep their
core behind a napi `ThreadsafeFunction` (`N/windows-input-hook/src/lib.rs:208-248`,
`N/linux-input-hook/src/hook.rs:271-310`, `N/linux-evdev/src/linux.rs:147-276`). They are
AGPL-3.0-or-later, as the client already is through `fluxer_markdown_parser`; ported modules
carry the attribution. The portal is not ported: `ashpd` 0.14 speaks it over zbus 6, which the
client already uses, where the fork's `global_shortcuts.rs` is on zbus 5.

### 5.3 UI and runtime

- `fluxer-ui` moves from `iced::application` to **`iced::daemon`** (Task 1 proves it): the
  process outlives its window, which a Wayland close-to-tray needs. `Shell` owns
  `Option<window::Id>`; `view` and `title` take the id; `window::oldest()` and
  `window::latest()` callers use the stored id. Widget state that lived in the closed window
  (scroll offsets, focus) is rebuilt from `App` and `Local`, which survive.
- A third sanctioned boundary, **`fluxer_ui::shell::WindowHost`**: the UI hands the window's
  raw handle to the injected host when the window opens and closes (`window::run`), so
  `fluxer-platform` can put the badge on it and activate it. The UI calls nothing else of it.
  `CLAUDE.md`'s crate rules gain the sentence.
- `apps/fluxer`: `shell_rt.rs` (single instance first of all in `main`, tray, autostart,
  badge, links, quit and restart) and `shortcuts_rt.rs` (back ends, the capture session),
  next to the other `*_rt.rs`; `runtime.rs` gets one routing arm each.
- New command-line options: `--autostart`, `--url <URL>` (and a bare `fluxer://…` or
  `flaxative://…` argument), `--task <open-settings>`, `--reset-window-state`,
  `--input-hook <auto|off|evdev|native>`, `--no-tray`.

### 5.4 Settings and persistence

`settings.toml` gains `[shell]` (the switches of §5.1), `[shell.window]` moves nothing: the
existing `[window]` keeps size, position and maximised; `[keybinds]` (`action = [combo, …]`,
a combo as `{ code, key, ctrl, alt, shift, meta, mouse, modifier_only, both_sides, global }`);
`[notifications]` (`unread_badge`, `[notifications.sounds]` `master_volume`, `disabled`,
per-sound switches). Synced: `afk_timeout`, `mention_flags` (the account's settings, through
the existing `PatchUserSettings`). Every table loads value by value, as `[voice.settings]`
does; a file from before loads the defaults; a file written now loads in the previous version.
Bindings are never logged, not even at trace.

### 5.5 New dependencies (each named by its task; `cargo deny` stays green)

`ashpd` 0.14 (MIT, zbus 6) for the portal; `tray-icon` 0.26 (MIT/Apache-2.0, Windows only);
`ksni` 0.3 (Unlicense, zbus 5 — a second zbus beside keyring's; Task 2 weighs it against a
400-line item over zbus 6); `x11rb` with `record` and `randr` (already in the tree at 0.13);
`evdev` 0.13 (MIT/Apache-2.0); for Task 4 `wayland-client` and `wayland-protocols` (in the
tree through winit). The single-instance transport uses tokio's Unix sockets and named pipes:
no new crate.

## 6. Tray

`tray_model` is recomputed after every `App::apply`; the runtime sends it to `Tray::set` only
when it changed.

- **Icon.** `tray::icon::render(appearance, indicator, size)` from the packaged logo
  (`packaging/logo/flaxative-small.svg`, rasterised once): `Colored` when "Use colored tray
  icon" (on by default since #1538, unlike the original), else monochrome — `White`, or
  `Black` on Windows with the light system theme (`AppsUseLightTheme`, re-read on
  `WM_SETTINGCHANGE`); the dot (top right, radius 0.22 × size, gap 0.0625, `#dd0000`) as
  `D/TrayIconImage.ts`. The monochrome glyph is the logo's roll drawn in one colour
  (`packaging/logo/tray/mono-mark.svg`, `mono-mark-small.svg` below 22 px), cropped and
  centred (#1538; the original's luminance cut-out gave a disc with a roll-shaped hole).
  Indicator = badge ≠ 0 (a dot for a count too).
- **Menu**, the original's order: Show / Hide Flaxative · Open settings · — · Status ▸
  (radio) · [in voice: — · Mute / Unmute microphone · Deafen / Undeafen · Disconnect from
  {channel} | Disconnect from voice] · — · [Update Flaxative now] · Check for updates · Copy
  build info · — · Restart Flaxative · Quit Flaxative. Rows 10 and 12 are absent.
- **Click**: toggles the window (hide when visible and not minimised, else show); double
  click (Windows) shows. On SNI, `Activate` is the click; hosts that only offer the menu
  (GNOME's extension on some versions) reach the same through "Show Flaxative".
- **Availability.** `TrayAvailability::{Available, NoHost, NoWatcher, Disabled}`. On Linux the
  item watches `org.kde.StatusNotifierWatcher` and its `IsStatusNotifierHostRegistered`; a
  host that appears later (the shell restarting, the extension being enabled) makes the tray
  available without a restart. While it is not available the original's rule applies: close
  closes, a hidden window is shown again (row 19), and Desktop settings show: "Your desktop
  has no system tray. On GNOME, install the AppIndicator extension." (new string).
- **Quit and restart**: `WindowCommand::Quit` runs the existing shutdown (gateway closed,
  writes landed, a ready update installed); restart relaunches with the same arguments minus
  `--autostart`, through the updater's relaunch path.

## 7. Window lifecycle, single instance, autostart

### 7.1 Window

- Close request → `shell::window::on_close`: `Hide` when the tray is available and "Close to
  tray" is on, else `Quit`. `Hide` is `window::set_mode(Hidden)` on Windows and X11, and
  `window::close` on Wayland (the daemon keeps running); "show" reverses it (`Windowed` +
  `gain_focus`, or `window::open` with the saved placement).
- While hidden: the gateway, voice, notifications and the status API run as before; the
  frame subscription and image animation stop (no window to draw).
- Start: with `--autostart` and "Start minimized" and an available tray no window is opened;
  the tray is the only surface. Otherwise the window opens with
  `restore(settings.window, displays())`.
- State: `Resized`, `Moved` and maximise changes are saved 500 ms after the last one and on
  close; position is recorded only where the platform reports it. "Remember size & position"
  off resets the stored state. `--reset-window-state` ignores and resets it.

### 7.2 Single instance (§12 for the threat model)

`main` acquires the instance **before** logging, settings or the runtime, right after
Velopack's hook and the argument parse. The scope is the data directory (so `--devserver`,
which uses a scratch directory, never collides with a real session).

- Primary: listens; each connection carries one length-prefixed JSON `InstanceMessage`
  (at most 4 KiB), answered `ok`, `busy` (shutting down) or `error`.
- Secondary: sends `Activate { token: $XDG_ACTIVATION_TOKEN }`, or `OpenUrl`, or `Task`, and
  exits 0. On `busy` or no answer within 2 s it waits up to 10 s for the lock and becomes the
  primary (the first is quitting, or is the updater's old process).
- **#754.** The updater's relaunch passes `--relaunched-from <pid>`: the new process waits for
  that pid to exit (10 s limit) before acquiring, and the old one releases the update lock
  and the instance lock before spawning (today the lock file descriptor leaks into the child:
  it is opened close-on-exec). A second instance during the quit wait is told `busy` and
  waits, so it no longer downloads the same release.

### 7.3 Autostart

- Windows: value `Forked.Flaxative` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
  = `"<install root>\flaxative.exe" --autostart` (Velopack's stub one folder above `current`
  when it exists, else the running executable, as `D/Autostart.ts:117-128`).
  `…\Explorer\StartupApproved\Run` is **read** to report "disabled in Windows settings"
  (first byte 3; the format is undocumented, so it is never written).
- Linux: `$XDG_CONFIG_HOME/autostart/flaxative.desktop` with `Exec="<$APPIMAGE or the
  executable>" --autostart`, `TryExec`, `X-GNOME-Autostart-enabled=true`. State `On` when the
  file exists, is not `Hidden` and its command exists; `Stale` when the command moved (the
  AppImage was moved): repaired at start when the setting is on.
- Not offered for a development build or an executable outside an install or AppImage
  (`Unavailable`), with the reason shown.

## 8. Global shortcuts

### 8.1 Actions (the registry `ShortcutAction::ALL`, append-only)

| Action | Kind | Default | Global-capable |
|---|---|---|---|
| `ToggleMute` | press | Ctrl+Shift+M, global on | yes |
| `ToggleDeafen` | press | Ctrl+Shift+D, global on | yes |
| `PushToTalk` | hold | none | yes |
| `PushToMute` | hold | none | yes |
| `ToggleVoiceActivity` | press | none | yes |
| `Disconnect` | press | none | yes |
| `AnswerCall` | press | Ctrl+Enter | no |
| `DeclineCall` | press | Escape | no |
| `ToggleSoundboard` | press | Ctrl+Shift+B | no |
| `ToggleCompactCallView` | press | Ctrl+Shift+V | no |

Ids on the wire (portal ids, settings keys) are the original's (`voice_toggle_mute`, …), so a
desktop's stored assignments mean the same in both clients. Reserved, not offered: the
priority actions, camera, switch channel, account switcher (§3 rows 66–69).

### 8.2 Key model and matching (as `D/GlobalShortcutMatcher.ts`)

A combo is one trigger — a key by DOM `code`, a mouse button (3 = back, 4 = forward; 1 from
native capture), or a modifier alone (optionally both sides) — plus the four modifiers. A
combo without modifiers matches whatever modifiers are held; with modifiers all four must
match. A printable single-character key also matches by layout (`layoutKey`), so "M" follows
the layout. Release is keyed on the key that pressed, not on modifiers. Holds: only the
transmit mode's are armed (`PushToTalk` in push-to-talk mode, `PushToMute` in voice
activity); the release delay (20–2000 ms, existing) applies when the last push-to-talk source
lets go; push-to-mute releases at once (`feat/input/state/HoldSources.ts`).

Back ends report `ShortcutInput { code, layout_key, modifiers, pressed }` — or, the portal,
`ShortcutEvent { action, pressed }` directly. Matching is in core; the back end knows no
actions except the portal's.

### 8.3 Back ends and their choice (as `D/GlobalShortcutsEngine.ts:376-398`)

1. Windows → `hook_windows`. 2. `--input-hook off` → none. 3. Linux, direct input on and a
keyboard readable → `evdev`. 4. Wayland → `portal`, unless `--input-hook native`, no portal,
or the portal has no GlobalShortcuts → none. 5. else → `xrecord` (pure X11 sessions only).
There is no silent fallback chain: a back end that fails to start is reported
(`permission` / `start-failed`) and the shortcuts work while the window is focused.

- **Windows** (port of `N/windows-input-hook`): `WH_KEYBOARD_LL` and `WH_MOUSE_LL` on a
  dedicated thread with its own message loop, always `CallNextHookEx` (nothing is swallowed),
  scan code → DOM code, the watchdog that reinstalls a hook Windows dropped (no event for 5 s
  while the pointer moved) after releasing what was held. Not seen: input while an elevated
  window has the focus, unless Flaxative is elevated too (Discord gives the same advice);
  some anti-cheat drivers filter low-level hooks *(unverified which)*. Both are in the
  notices, not worked around.
- **X11** (port of `N/linux-input-hook`): XRecord on a second connection, observe only;
  refused under XWayland (it would see only X11 clients' input).
- **Wayland portal** (`ashpd`; the state machine of `D/LinuxGlobalShortcutsPortal.ts`):
  register the app id with `org.freedesktop.host.portal.Registry` (needs the desktop entry of
  §10.1; portal ≥ 1.19.4), `CreateSession`, `ListShortcuts`; `BindShortcuts` with every
  global-capable action, its label and a preferred trigger, only after the user pressed "Set
  up" (consent `unset | granted | declined`, stored); `Activated` / `Deactivated` → press /
  release; `ShortcutsChanged` releases what changed; `ConfigureShortcuts` where the portal is
  version 2 (xdg-desktop-portal ≥ 1.21); recovery with the original's back-off. Keys are
  chosen in the desktop's settings; the page shows the assigned trigger. Hyprland: no dialog,
  the page prints the two config lines of the original. Plasma 5 → unsupported.
  **KDE push-to-talk**: KDE bug 484525 (open on Plasma 6.7) sends `Deactivated` then
  `Activated` when another key is tapped during a hold; the portal back end therefore holds a
  release for 60 ms and drops it if the press returns, and the page recommends direct input
  for push-to-talk on KDE (new string).
- **Direct input** (port of `N/linux-evdev`): opt-in ("Use direct input device access"),
  reads every keyboard and mouse of the seat without grabbing, only when the user can already
  read `/dev/input/event*` (the client never asks for the permission and never suggests
  adding oneself to `input` without saying what it means), only while the logind session is
  active, everything released when it is not.
- **Lifecycle**: a back end runs only while a global binding exists or the recorder is open
  (§3 row 77); held actions are released on suspend, lock and when the back end stops.

### 8.4 In-window keys

The window keeps handling its own keys: the four in-app actions, and every global-capable
action when no back end is active (or for a hold on the portal back end with a modified
trigger). `fluxer-ui/src/keybinds.rs` reads the bindings of §8.1 from `app.shell.keybinds`
instead of its fixed entries; the rest of its table is unchanged (row 80).

### 8.5 Settings → Keybinds

"Custom shortcuts" (the ten actions: recorder — "Press a key, mouse button, or gamepad button
to bind. Escape cancels." without the gamepad clause —, clear, "Conflicts with {label}", the
"Global shortcut" switch, hidden on the portal back end), "System-wide shortcuts" (Linux; the
strings of `SystemShortcutsSection.tsx`), "Default shortcuts" (the fixed table of
`keybinds.rs` as a read-only list; Ctrl+/ and Ctrl+Shift+H open the page). Voice & video keeps
its push-to-talk key field, now the same binding, with the notices of row 84.

## 9. Badge, attention, notification settings

- `shell::badge::compute`: `total = mentions + incoming friend requests`; `total > 0` →
  the count; else unread somewhere and "Enable unread message badge" → `Dot`; else `None`.
  The tray dot, the tooltip, the task bar badge and the window title's future unread prefix
  read the same value.
- Windows: an overlay icon drawn at run time (white digits on the accent red, or dark when
  "Use dark taskbar badge"; 1–9, "9+", a dot), set on the window through `WindowHost`,
  re-applied when the window is shown. Linux: `Update("application://flaxative.desktop",
  { count, count-visible, urgent })` on the session bus.
- Attention: a notification while the window is unfocused or hidden asks for attention
  (`window::request_user_attention(Informational)`); focusing stops it.
- Sounds: every sound the client plays passes `sound_allowed()` (cached 1 s) and the Sounds
  settings (master volume 0–200 %, "Disable all notification sounds", the per-sound switches).
- The Notifications page becomes the original's: General (desktop notifications, unread
  badge, inactive timeout), Mention preference, Sounds. Text-to-speech is row 62.

## 10. Identity on the desktop

### 10.1 Linux desktop entry

An AppImage installs nothing, yet the portal registry, notification grouping, the launcher
badge and link handling all need `flaxative.desktop`. At start (not for a development build,
not when a system entry exists, not when the user edited the file — a digest marker, as
`D/LinuxDesktopEntry.ts`) the client writes `~/.local/share/applications/flaxative.desktop`
(`Exec` = the AppImage path, `MimeType=x-scheme-handler/flaxative;x-scheme-handler/fluxer;`,
`Actions=open-settings;`) and the hicolor icons, and repairs a stale `Exec`.
`FLAXATIVE_DISABLE_DESKTOP_FILE=1` turns it off.

### 10.2 Raising the window on Wayland

winit 0.30 cannot focus a Wayland window (`focus_window` is empty) and iced does not pass an
activation token to a new window. Task 4 proves `xdg_activation_v1.activate(token, surface)`
on the window's raw surface, with the token from: a second launch (`XDG_ACTIVATION_TOKEN`), a
notification click (the notification server's `ActivationToken` signal), a tray click (SNI
`ProvideXdgActivationToken`). Fallback when the spike fails or no token came: an attention
request on an existing window, and a newly opened window otherwise (compositors usually focus
a new window; focus-stealing prevention may not).

### 10.3 Links

`flaxative://` is always registered. `fluxer://` is registered when no other handler holds it
(the Electron client may be installed) and always accepted on the command line (§18 Q4).
Validation as `D/DeepLinks.ts`: scheme and length (2 KiB), no host or query key that
normalises to `api | apibase | apiendpoint | domain | endpoint | gateway | host | instance |
instancekey | origin`, none of `"'<>\|` or control characters, the same URL again within 1.5 s
dropped. Routes: `invite/<code>` (the invite modal; never joins by itself), `users/<id>`,
`channels/@me[/<id>]`, `channels/<guild>/<channel>[/<message>]`, settings paths (the tabs the
client has). Anything else raises the window and does nothing more. Logged out, a link is
kept (one, the last) until login.

### 10.4 Windows

`xtask` packs `--aumid Forked.Flaxative` already; this sub-project adds the Desktop shortcut
(`--shortcuts Desktop,StartMenuRoot`; §18 Q9), a PowerShell check script
(`packaging/windows/check-install.ps1`: shortcut targets and AUMIDs, the `Run` value, the
URL scheme, the uninstall entry) for Charles and for the Windows runner where it can install,
and the live check that a toast shows under Flaxative and its click raises the window (#544,
#55's last box).

## 11. Companion apps (status API)

- #734: `selfVideo` and `selfStream` from the local camera and share switches; the local
  participant's `cameraOn` / `streaming` from the switches at once; `avatarUrl` for a default
  avatar = `http://127.0.0.1:<port>/avatars/default/<index>.png?token=…`, served from the
  client's bundled default avatars (same token, same origin rules, `Cache-Control: max-age`);
  the stale comment in `payload.rs`.
- Control, version stays 1, announced in `hello` as `"capabilities":["control"]` when on:
  WebSocket ops `{"op":"set_mute","value":bool}`, `set_deaf`, `toggle_mute`, `toggle_deaf`,
  `disconnect`; answered by the next `voice_status`. Off by default, its own switch "Let
  companion apps control your voice" under the existing section; an op while off is ignored
  (the original ignores unknown ops). At most 10 ops per second per client.
- The port warning string of row 87 when the bind fails.
- *Added 2026-12-03 (#1146):* `game` in `VoiceStatusPayload`, the native client's own
  member: the display name of the game the user plays (Game activity spec §16), appended
  and optional (no member at all when there is none). The version stays 1: an added
  optional member is backward compatible, and companion apps ignore members they do not
  know. Absent while game detection is off, the game is hidden, the user is invisible or
  streaming privacy is on.

## 12. Security and privacy

- **Key capture.** A hook sees every key. It never leaves `fluxer-platform::shortcuts`
  except as (a) a matched `ShortcutEvent`, or (b) during an open recorder, the one input
  being recorded. No key code, name or text is logged, traced, put in an error, a panic
  message, `--record` output or `--debug-info`; `ShortcutInput` and `KeyCombo` implement
  `Debug` as `…`. A test greps the log of a run that feeds the fake back end a sentence.
  Hooks run only while a global binding exists or the recorder is open, never swallow input,
  and stop on lock. The recorder session ends after 60 s.
- **Direct input** is opt-in, never elevates, never changes permissions, and is gated on the
  active session so another seat's or a locked session's typing is not read.
- **Single-instance channel.** Local, same-user only: the socket lives in the 0700
  `$XDG_RUNTIME_DIR/flaxative`, is 0600, and the peer's uid is checked; the pipe is created
  with `FILE_FLAG_FIRST_PIPE_INSTANCE` (no squatting) and `PIPE_REJECT_REMOTE_CLIENTS`, with
  a DACL for the current user only, its name carrying the user's SID. Messages are data, not
  commands: activate, a URL that passes §10.3, or one of a closed set of tasks. Nothing in a
  message is executed, used as a path or logged in full (a URL is logged as its route kind).
- **Links** never change the instance, never carry a token, never act without a confirming
  UI (an invite opens its modal).
- **Autostart and desktop entry** write only under the user's own configuration, only paths
  the client computed (quoted; a path with a newline or a quote is refused).
- **Status API control** is off by default, needs the token, and can only do what the tray
  menu can.
- **Overlay** (sub-project 11): takes no input (click-through, no keyboard interactivity),
  never injects into another process, shows only what the voice panel already shows.

## 13. Testing

CI has no display server, no tray host and no GPU, and no agent can run Windows code. So:

| Layer | How |
|---|---|
| Core | Table tests: tray menu per state; close / minimise decisions per (settings × availability × OS family); restore validation per display layout; link parsing (accepted, every rejection); badge; matcher (press, release, modifiers rule, layout key, both sides, holds per mode); system-shortcut state machine per desktop; proptests: any input sequence leaves no hold stuck after a reset, any link never panics. |
| Platform, pure | Icon rendering (pixel checks), key code tables (round trips, the fork's tables as vectors), autostart and desktop-entry file contents and state detection in a temp `XDG_*`, registry values through a `Registry` trait with an in-memory fake, the `InstanceMessage` codec. |
| Platform, private bus | As `tests/notify_session_bus.rs`: a fake `StatusNotifierWatcher` + host (registration, menu layout, activation, host appearing late), a fake `org.freedesktop.portal.Desktop` (registry, create, bind, activated / deactivated, changed, a restart), a fake LauncherEntry listener, a fake notification server with `Inhibited`. |
| Platform, sockets | Single instance on a temp runtime dir: second sender, `busy`, oversize and malformed messages, wrong uid refused (unit-tested check), the #754 handover. Windows: compiled and linted; the pipe test runs on the Windows runner (no display needed). |
| UI | Headless model tests and goldens for the Keybinds, Desktop and Notifications pages; the daemon's window lifecycle driven by synthetic events with a fake `WindowHost`. |
| Whole app | Devserver `shell` scenario with fake tray, fake back end and fake instance channel (the acceptance task). |
| Real desktop, opt-in | `FLUXER_DESKTOP_TESTS=1`: tray shown and clicked by a person; X11 XRecord with `xdotool` under Xvfb where installed (`FLUXER_X11_TESTS=1`); the portal on the developer's session; evdev through `uinput` when writable (`FLUXER_UINPUT_TESTS=1`). Never in `cargo xtask ci`. |
| Windows | Compiled and clippy-clean on the Windows runner; logic behind traits tested everywhere; the hook, tray, badge and registry code checked by Charles with `docs/acceptance/shell.md` and `check-install.ps1`. |
| Manual | One checklist section per OS / desktop (§2). |

## 14. In-game overlay (#705): feasibility and decision

**What Discord does (2025–26).** It rebuilt the overlay so that it no longer hooks the game's
renderer by default — "we're no longer trying to shove the Overlay directly into your game
and angering the anti-cheat gods" — works for windowed and borderless games only, and is
Windows only ("won't work on macOS or Linux"); a legacy injected overlay remains as an
option. That it is a separate topmost window is an inference from those statements.

**Techniques.**

| Platform | Technique | Works over | Does not | Verdict |
|---|---|---|---|---|
| Windows | Layered window: `WS_EX_LAYERED`, `TRANSPARENT`, `TOPMOST`, `NOACTIVATE`, `TOOLWINDOW`, per-pixel alpha, drawn on the CPU (`UpdateLayeredWindow`) | windowed, borderless, and "fullscreen" games that Windows runs with fullscreen optimisations (most DX11/12 titles) | true exclusive fullscreen | **first** |
| Windows | Injection (hooking `Present`) | everything | anti-cheat (allow-lists of signed overlays), needs code signing, crashes the game when wrong | **not planned** |
| X11 | Override-redirect ARGB window, empty input shape (XFixes) | any composited desktop | no compositor (no transparency); windows the compositor unredirects *(unverified)* | **first** |
| Wayland | `zwlr_layer_shell_v1`, overlay layer, empty input region, no keyboard interactivity | KWin, Sway, Hyprland, niri, river, labwc, COSMIC — the overlay layer is above fullscreen | **Mutter (GNOME) has no layer-shell**; may cost the game direct scanout while shown *(unverified)* | **first** |
| GNOME Wayland | the X11 window through XWayland | XWayland games *(unverified)* | native Wayland games | **fallback, to be proven**; else "not available on GNOME" |
| gamescope | X11 window with `GAMESCOPE_EXTERNAL_OVERLAY` inside gamescope's X server (as mangoapp) | Steam Deck, gamescope sessions | — | **second** (needs to find and join gamescope's display) |
| Linux | Vulkan implicit layer / GL preload (as MangoHud) | every mode and compositor | runs inside the game: crashes and anti-cheat exposure, one hook per API | **deferred**; only if the windows above prove insufficient |

**Decision.** A separate sub-project, **11 "In-game overlay"**. It ships, first: an
overlay that is its own native window (not an iced window: winit has no layer-shell and
cannot coexist with a second event loop), drawn on the CPU with `tiny-skia` so it takes no
GPU time from the game, on a thread of the client's process, in three back ends (Windows
layered, X11, layer-shell), showing the voice channel's participants with avatar, name,
speaking ring, mute and deafen marks. Deferred there: gamescope, the Vulkan layer, an
interactive overlay (anything that takes input). Not planned: injection.

**Data.** The overlay reads the same `VoiceStatusPayload` the status API publishes
(`selectors::voice_status`), handed over in-process through a watch channel, with avatars
from the image cache. Because the type is the status API's, the overlay can later become a
separate process fed by the API without redesign (§18 Q2); in-process is recommended first
because it needs no second binary in the updater and the packages, no token hand-over and no
second avatar cache, and a CPU-drawn window on its own thread cannot stall the client's UI.

**Sub-project 11's spec will contain:** the three back ends behind one `OverlaySurface`
trait; the renderer and its layout (corner, opacity, size, "only speakers" or everyone,
limits for large channels); when it shows (in voice and the client's window not focused; a
global shortcut `ToggleOverlay` appended to §8.1; never over the lock screen); settings
(Voice & video → Overlay); the per-monitor choice; the cost budget (no redraw unless the
payload changed; a speaking change within 50 ms); tests (the renderer by pixels, the back
ends by hand); its matrix and "why not on GNOME".

**Risks.** Fullscreen behaviour differs per game and per compositor and can only be found by
hand; an always-on-top window can trip anti-cheat heuristics even without injection
*(unverified; Discord's and Overlayed's approach suggests it is tolerated)*; HDR and
variable-refresh interplay; layer-shell on multi-GPU laptops.

**Spike in this plan** (Task 5, two days at most): three throw-away examples under
`crates/fluxer-platform/examples/overlay_*` showing a fixed bitmap, click-through, over a
fullscreen `glxgears`/`vkcube` on X11 and on KDE Wayland, the Windows one compiled for
Charles to run; a written result in the sub-project 11 issue (#705). Fallback if layer-shell
or the X11 window fails: sub-project 11 starts with the platforms that worked and says so.

## 15. Deferred, with reasons (beyond the table of §3)

| Item | To | Reason |
|---|---|---|
| Message keyboard mode (E, R, P, F, +, Alt+Enter), Shift+F10 (`dailyuse.md` rows `later (6)`) | 7 | A chat feature: it needs keyboard focus on message rows, which no shell work provides; it was parked on "6" for the Keybinds page only. |
| Rebinding all commands, built-in shortcuts off, keybind sync | 7 | §3 rows 80–81. |
| Custom title bar, zoom, hardware acceleration switch | 7 | Appearance and renderer work (§3 rows 25, 28, 94). |
| Portable mode (`.portable` marker) | 7 | `Paths::under` exists; the marker, the updater's and autostart's behaviour in it need their own decisions. |
| COM toast activator, jump list, task bar progress | 7 | Windows COM code agents cannot run, each of small value. |
| Background portal (staying alive on GNOME without a tray) | 7 | GNOME's "background apps" list could stand in for a tray; needs the portal's `SetStatus` and a design of its own. |
| Session restore protocol (`xdg-session-management`) | 7 | Would give position restore on KDE Wayland; winit 0.30 has no support. |

## 16. Risks and what could not be verified

- **`iced::daemon` conversion** touches the heart of `fluxer-ui` (`app.rs`: `view`, `title`,
  every `window::oldest()`/`latest()`), and reopening a window rebuilds every widget's state;
  screenshots and headless tests build the shell another way and must keep working. Task 1
  proves it before anything depends on it; its fallback keeps `iced::application`, hides on
  Windows and X11, and on Wayland minimises instead of hiding.
- **GNOME without the extension has no tray**, and no API says "the user will see this
  icon" — only that a host registered. A panel that registers and hides icons cannot be told
  apart.
- **Wayland push-to-talk** depends on each compositor's `Deactivated`; KDE's bug is known,
  GNOME's and Hyprland's release behaviour was not tested. Whether a portal trigger can be a
  mouse button is unknown. Sway and COSMIC have no portal at all.
- **Nothing for Windows was run.** Hooks, tray, badge, registry, pipe DACL and the layered
  window are compiled only; the first real run is Charles's. The Velopack stub path, the
  `vpk` flag names and `StartupApproved` (undocumented) are from reading, not from a machine.
- **UIPI and anti-cheat**: that a medium-integrity hook sees nothing over an elevated window
  is known behaviour; which anti-cheat drivers filter low-level hooks, and whether Raw Input
  would fare better, could not be sourced (§18 Q3).
- **Wayland activation**: `xdg_activation_v1.activate` on winit's surface from outside winit
  is plausible but unproven; whether `notify-rust` exposes the `ActivationToken` signal and
  whether hosts call `ProvideXdgActivationToken` was not checked.
- **XRecord under a compositor-less or XWayland session**, and X11 `Moved` events giving
  frame or client coordinates per window manager, need a person at a desktop.
- **Unity LauncherEntry** signature and Dash to Dock support are from memory and a KDE source
  file, not from the (unreachable) specification.
- **`ksni`** is Unlicense (not in `deny.toml`'s allow list) and on zbus 5.
- **"Switch voice channel"** (row 68): the handler was not read; it is reserved, not built.
- **Sounds**: which notification sounds the native client already plays, and where their
  volumes live, was not inventoried; the Sounds task starts by listing them.
- The overlay's fullscreen and anti-cheat behaviour (§14).

## 17. Parity plan

- New `docs/parity/shell.md`: every row of §3 with done / later (7) / later (11) / not
  planned + reason, and the platform matrix of §4 with what was checked by hand and by whom.
- `settings.toml`: the owner-6 entries set to `done` or re-owned — `advanced-autostart`,
  `advanced-start-minimized`, `advanced-remember-window-state`, `advanced-tray-icon`,
  `advanced-minimize-to-tray`, `advanced-close-to-tray`, `keybinds-ptt`, `keybinds-mute`,
  `keybinds-deafen`, `keybinds-defaults`, `notifications-unread-badge`,
  `notifications-master-volume`, `notifications-afk-timeout` → `done`; `keybinds-custom`,
  `keybinds-shortcuts` → `done` with "Partial:" (voice actions only) and the follow-up issue;
  `advanced-native-title-bar`, `advanced-hardware-acceleration` → owner 7;
  `desktop-source-maps` → `dropped`. New fork-less entries for "Use colored tray icon", "Use
  dark taskbar badge", the companion control switch and the direct-input switch.
- `voice.md` row "Voice keybind actions" → done (Partial: the reserved actions);
  `dailyuse.md` keybind rows → done, or `later (7)` per §15.
- `README.md`: the "Desktop shell" notes move into `shell.md`; `xtask parity-check` gains
  `shell.md`, owner `"11"`, and `"6"` in `FINISHED`.

## 18. Questions for Charles (non-blocking; the recommended choice is what gets built)

- **Q1 — Split.** Recommended: sub-project 6 "Desktop shell" (this spec, 44 tasks) and a new
  **sub-project 11 "In-game overlay"** (§14), with only the overlay spike here. Alternative:
  the overlay inside 6 (about 15 more tasks, and the shell waits for the overlay's manual
  testing).
- **Q2 — Overlay process.** Recommended: a thread of the client with its own native window,
  fed in-process by the status payload type. Alternative: a separate `flaxative-overlay`
  program fed by the status API (survives a client crash, could serve the Electron client
  too; costs a second binary in every package and update).
- **Q3 — Windows key capture.** Recommended: low-level hooks, as the original
  (`N/windows-input-hook`), pass-through. Alternative: Raw Input with `RIDEV_INPUTSINK`
  (Microsoft's recommendation for monitoring; no hook timeout to be dropped by) — worth
  trying if hooks prove flaky in games; the back-end trait allows both.
- **Q4 — `fluxer://`.** Recommended: always register `flaxative://`; register `fluxer://`
  only when nothing else holds it, and accept it on the command line. Alternative: always
  claim `fluxer://` (links from the web app open Flaxative even with the Electron client
  installed).
- **Q5 — Autostart default.** Recommended: **off**, with the switch in Desktop settings; a
  nightly-channel client that adds itself to login unasked is a surprise. Alternative: on at
  first run, as the original (`feat/platform/utils/Autostart.ts`).
- **Q6 — Tray on GNOME without the extension.** Recommended: no tray, close quits, the
  settings explain. Alternative: keep running without any surface (reachable only by
  launching again), as some clients do — confusing.
- **Q7 — Companion control.** Recommended: add mute / deafen / disconnect ops to the status
  API behind a switch that is off by default, so the MiraboxMixer bridge can drop Chromium
  remote debugging. Alternative: read-only API, the bridge keeps to the Electron client.
- **Q8 — Direct input.** Recommended: offer it (opt-in) as the original does; it is the only
  system-wide path on Sway and COSMIC and the dependable push-to-talk on KDE. Alternative:
  leave it out and document "focused only" there.
- **Q9 — Windows shortcuts.** Recommended: Start menu and Desktop. Alternative: Start menu
  only (today).
- **Q10 — Close to tray by default.** Recommended: on, as the original (a first-time user
  who closes the window stays in voice). Alternative: off, with a one-time hint.
- **Q11 — Tray library on Linux.** Recommended: decided by Task 2 — `ksni` if `cargo deny`
  accepts Unlicense and the second zbus, else the client's own item over zbus 6.
  Alternative: `tray-icon`'s GTK back end (brings GTK 3 into the AppImage).
- **Q12 — Live testing.** Recommended: Charles runs `docs/acceptance/shell.md` on Windows 11,
  KDE Wayland and one GNOME machine; community testers cover Sway / Hyprland through the
  bug-report forum. Nothing in the build contacts the live server.

## 19. Sources

Portal: flatpak.github.io/xdg-desktop-portal (`GlobalShortcuts`, `host.portal.Registry`,
`Background`), its `NEWS.md` (1.19.4 registry, 1.21.0 `ConfigureShortcuts`);
release.gnome.org/48/developers; wiki.hypr.land (global binds);
github.com/emersion/xdg-desktop-portal-wlr issue 240; pop-os/xdg-desktop-portal-cosmic
`cosmic.portal`; bugs.kde.org 484525, 483640, 523063. Crates: docs.rs `ashpd` 0.14, `ksni`
0.3, `tray-icon` 0.26 and its changelog, `global-hotkey` 0.10 (X11 grabs and a 50 ms release
poll on Windows: not used), `interprocess`. Windows: learn.microsoft.com
(`LowLevelKeyboardProc`, `RegisterHotKey`, `RAWINPUTDEVICE`, `CreateNamedPipe`, toast
notifications for unpackaged apps), devblogs.microsoft.com/directx "Demystifying Fullscreen
Optimizations", docs.velopack.io (shortcuts, installer). Linux desktop:
specifications.freedesktop.org/autostart; wayland.app (`wlr-layer-shell-unstable-v1`,
`xx-session-management-v1`); gitlab.gnome.org/GNOME/mutter issue 973; bugs.kde.org 510544,
367086; ValveSoftware/gamescope `steamcompmgr.cpp`; github.com/trigg/Discover;
github.com/overlayeddev/overlayed. Discord: discord.com/blog/player-release-q12025 and
"how to use Discord's in-game overlay" (April 2025). winit 0.30.13 and iced 0.14 were read in
the local cargo registry (`platform_impl/linux/wayland/window/mod.rs`: `set_visible`,
`focus_window`, `outer_position`; `iced_runtime/src/window.rs`; `iced/src/daemon.rs`).
