# Fluxer Native — program overview

Date: 2026-11-11
Status: approved in conversation (Charles, 2026-11-11)

## Purpose

Replace the Electron desktop app for `fluxer.forked.io` with a native Rust client for
Windows and Linux. The client must be a full replacement: text chat, voice, screen share
(sending and watching), camera, soundboard, settings, tray/autostart, notifications and
auto-update, with a look and feel very close to the original.

The trigger was a screen-share artifact (a flickering black line visible to every viewer)
produced inside the Chromium capture/encode pipeline the Electron app depends on. The
goal is broader: a client the community uses day to day that does not depend on Chromium
at all.

## Decisions (fixed for the whole program)

| Topic | Decision |
|---|---|
| Platforms | Windows 10/11 x64, Linux x86_64 (Wayland first, X11 supported). No macOS. |
| Server | Unchanged. The client speaks the existing REST API, gateway (JSON over WebSocket) and LiveKit SFU of the fork at `~/src/fluxer-soundboard`. Coexists with Android, web and remaining Electron clients in the same rooms. |
| Instance | Targets the fork instance first; speaks the upstream Fluxer protocol so it works on any instance. Fork-only features (soundboard) degrade gracefully when the server lacks them. |
| Repository | Separate private Forgejo repo `charles/fluxer-native` (local `~/src/fluxer-native`). Depends on the fork's reusable Rust crates (`markdown_parser`, `libfluxwebp`, `linux-portals`, `linux-audio-capture`, `linux-notifications`, `win-game-capture`, `win-process-loopback`, `hardware-encoder`, …) as git dependencies pinned to a fork commit. |
| UI toolkit | `iced` (Elm architecture, `wgpu` renderer, `winit`), plus a custom `wgpu` video widget. Chosen for cross-platform parity and for an architecture that suits parallel agents. `gpui` and `egui` considered and rejected; webviews (Tauri) excluded because WebView2 is Chromium. |
| Workflow | Optimised for many agents working in parallel: small crates with explicit interfaces, headless-testable core, fixtures instead of live servers, CI on both OSes per push, independent reviewer per task, human-triggered merges. |
| Look and feel | Clone, don't reinterpret. Theme tokens, dimensions, fonts, icons, shortcuts and context menus are derived from the web app's CSS and code; every screen is accepted against a side-by-side screenshot of the Electron app. Divergences are listed explicitly in the owning spec. |
| Parity | A settings parity list extracted from the Electron app's settings index (`settings_utils/search_index/*Index.ts`) is kept in `docs/parity/settings.toml`; CI fails if a setting has no status. Fork additions are named parity items (see below). |

## Fork additions that must survive (from `git log b80ae44b7..main` in the fork)

- Soundboard: 200 slots, 30 s clips up to 20 MiB, stereo uploads, favourites, three sounds
  per row in the picker, upload button in the picker, 10 sends per 10 s per user, own icon.
  Server contract: `/guilds/:id/soundboard-sounds`, `/soundboard-default-sounds`,
  `/channels/:id/send-soundboard-sound`; permissions USE_SOUNDBOARD (1<<42),
  USE_EXTERNAL_SOUNDS (1<<45); events GUILD_SOUNDBOARD_SOUND_* and VOICE_CHANNEL_EFFECT_SEND.
- Local voice status API for companion apps: loopback server on 127.0.0.1:21863 (stable),
  WebSocket push at `/status` plus one-shot GET, token required, web origins refused, 15 s
  heartbeat, "Companion apps" settings section (toggle, copy URL/token, regenerate token).
  Stream Dock / Mirabox plugins depend on it. The MiraboxMixer `fluxer-voice-bridge.mjs`
  currently uses Chromium remote debugging (port 9339), which a native app cannot offer;
  that bridge moves to the status API, which may need write operations (mute/deafen).
- Kokoro TTS natural voice for read-aloud (Kokoro-82M, ONNX, 12 US/UK voices, Accessibility
  settings toggle and voice picker, English locales).
- Self-hosted default instance, updates-off build switch, auto-update from the Forgejo feed
  (`desktop-latest` prerelease; Velopack on Windows, AppImage feed on Linux).
- Inline Markdown highlighting in code previews (a Markdown-aware highlighter on top of the
  block-only grammar).

## Sub-projects and order

Each sub-project gets its own design spec, implementation plan and build cycle. Order was
chosen so the Chromium-free screen share reaches users as early as possible while the
Electron app covers the rest in the interim.

| # | Sub-project | Delivers | Deferred items from earlier sub-projects that land here |
|---|---|---|---|
| 1 | Foundation | Workspace, protocol crates, state store, iced shell, login, guild/channel list, live message reading, plain-text sending, settings skeleton, parity list, CI, release artifacts | — |
| 2 | Voice | LiveKit join/leave, audio devices, mute/deafen, speaking indicators, per-user volume, soundboard, the fork's codec-negotiation data-channel protocol, status API payload | Voice state, soundboard, status API body |
| 3 | Screen share | Capture (xdg-desktop-portal/PipeWire on Linux, Windows Graphics Capture on Windows), encode and publish via the LiveKit Rust SDK (NVENC/AMF/QSV where available), stream audio capture, watching streams with the wgpu video widget, stream settings | Screen share send/watch |
| 4 | Text chat | Rich composer, attachments and uploads, reactions and emoji (custom emoji, GIFs), embeds/unfurls, replies, threads, search, pins, DMs polish | Attachments, reactions, rich composer, embeds |
| 5 | Camera | Camera capture and publish, camera tiles | Camera |
| 6 | Desktop shell | Tray, autostart, global shortcuts (fork input-hook crates), notification settings, Velopack/AppImage auto-update feed, companion-app bridge replacement | Tray, autostart, shortcuts, auto-update |
| 7 | User settings | The light theme and the five base themes chosen at run time, Comfy and Dense, font size, zoom, time and date formats; the Account tab (password on a username instance, recovery kit, two-factor authentication with backup codes, the passkey list, devices, authorized apps, disable, delete); Privacy (profile privacy, friend requests, direct messages, calls, group chats, voice activity sharing, data export, message deletion); the accessibility switches that have something to act on; streaming privacy with the optional OBS/XSplit detection; the Advanced rows found nowhere else; the typed account settings (Settings spec `2026-11-22-fluxer-native-settings-design.md`; built, its list is `docs/parity/usersettings.md`). Not in it: rows 13–20 below | Light theme, the Account tab, compact display, streaming privacy, typed settings (Settings spec §3.1) |
| 11 | In-game overlay | Who is in the voice channel and who is talking, drawn over games on Windows and Linux (#705): a click-through panel of the client's own process (Wayland layer-shell, X11 override-redirect, Windows layered window) drawn by iced's software renderer, Voice & video → Overlay settings, the "Toggle voice overlay" shortcut (Overlay spec `2026-11-20-fluxer-native-overlay-design.md`; built, its feature list is `docs/parity/overlay.md`, the owner's checks `docs/acceptance/overlay.md`). Not in it: exclusive fullscreen on Windows (never), GNOME (not shown working, #1064), gamescope sessions (#1058) | — |
| 12 | Game activity | What the user is playing and a quick share of it (#872): game detection from process facts only (Steam on Linux and Windows, games added by hand; never touching a game's process), "Playing <game>" with a live time to the other Flaxative users through the presence's `activities` field of the owner's server fork (only on a server that advertises it; nothing is sent to one that does not), shown in the member, DM and friends lists, profiles and voice rows; Privacy & safety → Game activity (off by default); "Stream <game>" in the voice panel, the call view, the tray and a shortcut; the overlay's "Only while a game is running" (Game activity spec `2026-11-21-fluxer-native-game-activity-design.md`; built, its feature list is `docs/parity/activity.md`, the owner's checks `docs/acceptance/activity.md`). Not in it: the server change (the fork's own plan), the web client drawing activities (#1150), other launchers (#1144), cover art (#1147). Square Steam game icons are built on top (game icons spec `2026-11-28-fluxer-native-game-icons-design.md`, #1502: the member list and the profile card; the server fetches them from Steam; `docs/acceptance/game-icons.md`); cover art is not | — |
| 13 | Pop-out windows | "Pop out video / user / stream / call" and the voice popout window on a multi-window shell (Settings spec §4.2; #1236) | Pop-outs (#994, #182) |
| 14 | Multiple instances and accounts | One window signed in to several Fluxer instances (and several logins on one) at once: an account per instance under a thin top layer, the rail grouped per account with its own home, add/remove/reorder in Settings → Accounts, notifications, badge and tray across accounts, one call for the whole client, per-account storage and keyring entries, the "Flaxative Preview" test build (spec [`2026-11-24-fluxer-native-multi-instance-design.md`](2026-11-24-fluxer-native-multi-instance-design.md), plan [`../plans/2026-11-24-fluxer-native-multi-instance.md`](../plans/2026-11-24-fluxer-native-multi-instance.md); #1278, folds in #1237; built on the integration branch `multi-instance`, which merges into the main line only once Charles has tested the Preview build; its deviations are `docs/parity/multi-instance.md`, the owner's checks `docs/acceptance/multi-instance.md`) | "Switch accounts", the Themes tab's "This account" |
| 15 | Voice messages | Recording, the waveform and the upload of voice messages from the composer (Settings spec §4.2; #1238; `2026-12-04-fluxer-native-voice-messages-design.md`) | "Send voice message", Ctrl+Alt+V |
| 16 | Read aloud | "Speak message", `/tts`, narration, the Kokoro "Natural voice", text-to-speech notifications (Settings spec §4.2; #1239) | Text to speech (#928) |
| 17 | Interface language and spellcheck | A string catalogue, the original's 44 locales, regional formats, right-to-left layout; spellcheck (Settings spec §4.2; #1240) | i18n, spellcheck |
| 18 | Theme files and sharing | Theme CSS through a bounded native engine (approved 2026-12-23; before that, files of colour variables only), "Your themes", a colour editor, theme links, the tray's custom CSS switch, the custom title bar (Settings spec §4.2, §18 Q2; #1241) | Custom themes, the Quick CSS window, `theme/…` links |
| 19 | Keyboard | Rebinding every command, keybind sync, message keyboard mode, screen-reader announcements (Settings spec §4.2; #1242) | Rebinding (#937) |
| 20 | Parity remainder | The long tail left once 13–19 are named: favourites, guild folders, per-community profiles, the Active now panel, sensitive content, connections, adding a passkey, search engines, applications, the debug dialogs, and the earlier lists' remaining `later` rows; to be split again (Settings spec §4.2; #1243) | Everything the parity lists still name |
| 21 | Member cosmetics | Members dress up their row in a community's member list: a banner behind the row (anchored right, fading toward the name, still by default, animated only while the row is hovered) and a font for their own name, chosen per community with "Use in all communities", from banners the instance admin or communities upload and fonts the instance admin curates; community Banners tab, "Banners from other communities", "Block this banner here", "Reset banner and font", Accessibility → "Show member name styles". Only on a server that advertises it (the owner's fork, branch `feature/member-cosmetics`); nothing is sent to one that does not (spec [`2026-11-25-fluxer-native-member-cosmetics-design.md`](2026-11-25-fluxer-native-member-cosmetics-design.md), plan [`../plans/2026-11-25-fluxer-native-member-cosmetics.md`](../plans/2026-11-25-fluxer-native-member-cosmetics.md); supersedes #1414; built on the integration branch `cosmetics`, which merges into `settings` only on Charles's go; its feature list is `docs/parity/member-cosmetics.md`, the owner's checks `docs/acceptance/member-cosmetics.md`). The plan called it sub-project 15, the number of Voice messages; it is 21 since #1486. Personal name banners (#1516) extend it: a member-list banner of the user's own (one by default), uploaded from the "Your banner" card of both picker hosts and worn in one community or all of them, and a community switch, Moderation → "Show members' own banners" (bit 0 of `nameplate_flags`); only on a server whose READY lists `personal_nameplates` (the fork's `feat-personal-nameplates`, PR 29); spec [`2026-11-28-fluxer-native-personal-name-banners-design.md`](2026-11-28-fluxer-native-personal-name-banners-design.md), plans [`../plans/2026-11-28-personal-name-banners-server.md`](../plans/2026-11-28-personal-name-banners-server.md) and [`../plans/2026-11-28-personal-name-banners-client.md`](../plans/2026-11-28-personal-name-banners-client.md), integration branch `feat-personal-nameplates`, owner's checks `docs/acceptance/personal-name-banners.md`. Not in it: a Flaxative "Instance" section (#1493), the web client drawing cosmetics | Community banner (#1414) |

Nothing is out of scope for the program; the tables above only say *where* each item is
built.

## Cross-cutting principles

- `fluxer-core` never imports `iced`; `fluxer-ui` never does I/O; protocol changes start in
  `fluxer-proto` with a recorded fixture.
- No agent or CI job needs credentials or the live instance; fixtures and a dev server
  stand in for it.
- Server data never panics the client; unknown events and fields are tolerated.
- Merges to `main` are triggered by Charles. Nothing on the live server changes as part of
  this program.
