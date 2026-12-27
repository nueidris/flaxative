# Fluxer Native — User settings design (sub-project 7)

Date: 2026-11-22
Status: written by an orchestrator sub-agent at Charles's request ("remaining user settings
pages … fills in settings the original has and Flaxative doesn't"). **Not yet reviewed by
Charles.** The scope decision of §4 is a proposal; the choices he may want to overrule are
in §18. None of them blocks the start of the build except Q1 (the scope itself).

Inputs: the program overview (sub-project 7, "Parity long tail"), every earlier spec and plan
that deferred something "to sub-project 7" (§3.1), the Profile design and plan (a slice of
this sub-project, delivered early; the model for this document together with the Game
activity design), the code on `origin/textchat` (d9c359caa), `docs/parity/settings.toml`
(68 entries `planned`, owner 7), `docs/parity/*.md` (about 110 rows `later (7)`), the
recorded discovery document of the instance (`fixtures/rest/well_known.json`), and the
original at **`~/src/fluxer-upstream-sync` (branch `sync/upstream-2026-11-21`, 45cc79a94,
read-only)**. The earlier specs read `~/src/fluxer-soundboard`; this one was told not to
touch it. The two differ (the upstream sync is newer): an implementer reads the checkout
this document names and, where a task says so, records what differs on the fork.

Path prefixes: `app/` = `fluxer_app/src/features/`, `T/` =
`app/user/components/modals/tabs/`, `SU/` = `app/user/components/settings_utils/`, `api/` =
`fluxer_api/src/api/`, `sch/` = `packages/schema/src/`, `const/` = `packages/constants/src/`,
`proto/` = `packages/schema/proto/fluxer/user/preferences/v1/`. Line numbers are at
45cc79a94, were collected by reading (not by running anything) and are approximate (±3); an
implementer re-reads the file before relying on a value. Strings quoted are the original's
English source text; where a string is not quoted the task copies it from the file named.
A fact marked *(unverified)* is repeated in §16.

Nothing was built or run to write this document, and no server was contacted.

## 1. Goal

A daily user of Flaxative on a small self-hosted instance no longer needs the web or
Electron client to change how the client looks, who may reach them, or how they sign in.
Today eleven of the settings tabs are placeholders reading "Coming in sub-project 7", and
the Appearance tab says "Dark is the only theme for now. The light theme and custom themes
are coming in sub-project 7."

Built here, ranked by what such a user misses (the order is also the build priority; if the
sub-project has to be cut short, it is cut from the bottom):

1. **Themes**: Light, Coal, Dark (legacy) and System beside Dark, chosen on Settings →
   Themes, synced through the account's `theme`. This needs the UI to stop assuming one
   palette, which is most of the work.
2. **Message display and scale**: Comfy or Dense, the space between message groups, the
   chat font size, the app zoom level (with Ctrl + / − / 0), 12- or 24-hour time and the
   date format.
3. **Account**: change the password, the recovery kit, the signed-in devices (sign out one
   or all others), two-factor authentication with an authenticator app and backup codes,
   the list of passkeys (rename, delete), authorized apps, disable and delete the account.
4. **Privacy**: who may see the full profile, send a friend request, send a direct
   message, call, or add to a group chat; voice activity sharing; exporting one's data;
   deleting one's messages.
5. **Accessibility**: saturation, underlined links, dimmed strikethrough, DM message
   previews, the animation switches (emoji, GIFs, stickers, the GIF picker), reduced
   motion, the keyboard switches that have something to act on.
6. **Streaming privacy** (streamer mode): the switch, its four options, and everything it
   masks — in the window, the tray, the overlay and the game activity.
7. **The Advanced rows that are nowhere else**: developer mode, "Hide messages from blocked
   users", "Send file messages in order", the voice channel join behaviour, keyboard hints.
8. **Typed user settings**: `fluxer_proto::UserSettings` and the `accessibility` and
   `privacy` blocks of the synced preferences, typed, with everything unknown kept.

### Non-goals

Each has a row in §3 and a reason in §4.2 or §4.3: pop-out windows, multiple accounts,
recording voice messages, text to speech, the interface language and spellcheck, custom
themes (theme files, the colour editor, quick CSS, theme links), rebinding every shortcut,
favourites and guild folders, per-community profiles, connections, registering a passkey,
applications and bots, the sensitive-content filters, everything billing. No change on the
server.

## 2. Acceptance

Charles's checklist (`docs/acceptance/settings.md`, written by the last task) in short, on
the real instance, with a web client open on the same account in a private browser window:

1. Settings → Themes: each of the five base themes repaints the whole window at once, with
   no restart; the web client follows within seconds, and a change made there repaints
   Flaxative. "System" follows the desktop's dark/light switch while the client runs.
2. In the light theme nothing is unreadable: chat with embeds and code blocks, the member
   list, a context menu, a modal, the voice panel, a call with a stream, every settings
   page, the tray menu, the overlay.
3. Dense, the group spacing, the font size and the zoom each change the chat at once; Ctrl
   +, Ctrl − and Ctrl 0 zoom; 24-hour time changes every time shown, including message
   dividers and `<t:…>` timestamps.
4. "Change password": the modal, the identity check, the new password; the client stays
   signed in, the web client is signed out, and signing in again there works with the new
   password only. A restart of Flaxative needs no new sign-in.
5. "Create recovery kit" shows a key once. Devices lists the other session; "Sign out all
   other devices" signs the web client out.
6. "Set up" two-factor: the QR code scans in an authenticator app, the code is accepted,
   ten backup codes are shown; signing in again asks for a code; "Turn off" removes it.
7. Privacy: with "Everyone" off and "Community members" off, a second account sharing only
   a community cannot send a friend request; with direct messages from community members
   off it cannot open a DM; "Block all incoming calls" makes its call not ring.
8. "Export my data" shows a status line that ends in "Download export", which opens the
   browser. "Delete my messages" with a date range removes exactly those messages.
9. Streaming privacy on: the Account page is the gate, an invite link in chat is masked,
   no notification and no sound, the tray shows no name, the overlay and the game activity
   stay quiet. Off: everything is back.
10. The log (`--debug-info`, the log file) contains no password, code, secret, recovery
    key, backup code, session id hash, IP address, location or export link.

The automated acceptance test (§13) covers 1 and 3–9 against the devserver and asserts 10;
2 is covered by the light goldens and finished by eye.

## 3. Inventory

### 3.1 What was deferred "to sub-project 7"

Every hit of `grep -rnI "sub-project 7"` over `crates/`, `apps/`, `docs/` at d9c359caa,
grouped; and the `later (7)` rows of `docs/parity/*.md`, which say the same thing in
another spelling. "Here" = built by this sub-project; a name = the follow-up of §4.2; "n/a"
= §4.3.

| # | Deferred item | Source of the deferral | Goes to |
|---|---|---|---|
| D1 | Light theme | `crates/fluxer-ui/src/screens/settings/appearance.rs:29`; program overview row 7 | here |
| D2 | Custom themes, custom CSS, the tray's "Turn on / off custom CSS", the Quick CSS editor window | `appearance.rs:29`; `crates/fluxer-core/src/shell/tray.rs:153`; `docs/parity/shell.md:48,70`; Desktop shell spec §3 row 12 | one theme from a CSS file and the tray's "Turn off custom theme": here (§6.3); the rest: Theme files and sharing |
| D3 | Theme links (`theme/…`) | `docs/parity/shell.md:87`; Desktop shell spec §3 row 41 | Theme files and sharing |
| D4 | Gift links (`gift/<code>`) | same row | n/a |
| D5 | Typed `UserSettings` | `crates/fluxer-proto/src/models/settings.rs:3`; Foundation plan line 109 | here |
| D6 | Every placeholder panel "Coming in sub-project 7" (thirteen in `crates/fluxer-ui/tests/form_widgets_settings_rows.txt`) | `screens/settings/placeholder.rs`, `fluxer-core/src/settings_tabs.rs` | here or re-owned (§14) |
| D7 | Streamer mode ("Streaming privacy"); the overlay and the game activity follow it | Game activity spec §9.4 (line 636); Overlay spec line 560; `settings_tabs.rs` section `streamer-mode` | here |
| D8 | Pop-out windows: "Pop out video / user / stream / call", the voice popout window | `docs/acceptance/camera.md:296` (#994); `docs/acceptance/screenshare.md:347` (#182); Camera spec line 55; Screen share spec line 773; `docs/parity/{camera.md:104,screenshare.md:154,173,voice.md:117,shell.md:70}` | Pop-out windows |
| D9 | Recording voice messages ("Send voice message", Ctrl+Alt+V) | Text chat spec line 838 (Q3); `docs/parity/textchat.md:61`, `dailyuse.md:310` | Voice messages |
| D10 | Search engines, translators, reverse image search and their menu items | Text chat spec line 845 (Q5); `docs/parity/settings.toml:473,483,493`; `textchat.md:151,191` | Parity remainder |
| D11 | Guild soundboard tab, forum and media channel settings, guild folders | Text chat plan line 1013; Text chat spec lines 1037, 1304; `serveradmin.md:99` | not user settings: sub-project 10 (server administration, second part) or the Parity remainder |
| D12 | Camera backgrounds and blur | `docs/acceptance/camera.md:295` (#993); Camera spec line 595 | stays its own follow-up (#993) |
| D13 | Rebinding every command, "Disable built-in shortcuts", keybind sync; message keyboard mode | `docs/acceptance/shell.md:280` (#937); `docs/parity/settings.toml:749,758`; `dailyuse.md:275,305,306` | Keyboard |
| D14 | Custom title bar, "Use native title bar" | `docs/parity/settings.toml:668`; `shell.md:66` | Theme files and sharing (it exists for themed windows) |
| D15 | Custom notification sounds, per-sound volume | `docs/parity/settings.toml:940`; `shell.md:112` | Parity remainder (needs the sound pipeline of sub-project 10) |
| D16 | "Activity sharing" (the original's voice activity) | Game activity spec line 579 | here |
| D17 | Text to speech: "Speak message", TTS notifications, Kokoro "Natural voice" | program overview row 7; `docs/parity/textchat.md:149`, `shell.md:113` (#928) | Read aloud |
| D18 | Compact display, message-group spacing; zoom keys | `docs/parity/textchat.md:109`; `dailyuse.md:313`; `shell.md:69` | here |
| D19 | The Account tab (password, 2FA, devices, disable, delete) | Profile spec §12, §17 Q3; `docs/parity/profile.md:72` (#1101) | here |
| D20 | Per-community profiles, time zone, badges | `docs/parity/profile.md:39,48,50,56,69` (#1092, #1094, #1095) | Parity remainder |
| D21 | Developer-mode menu items (Debug …, Copy device ID), "Copy build info", "Copy voice diagnostics" | `docs/parity/dailyuse.md:76,96,114,162,179,199`; `voice.md:120,131`; `serveradmin.md:141` | the switch here; the debug dialogs in the Parity remainder |
| D22 | "Switch accounts" | `docs/parity/dailyuse.md:199` | Multiple accounts |
| D23 | Favourites | `docs/parity/dailyuse.md:67,173,184` | Parity remainder |
| D24 | "Hide messages from blocked users", the faded option for muted channels, unread badge customization | `docs/parity/dailyuse.md:216,219,241` | first two here; the third in the Parity remainder |
| D25 | Spellcheck, full i18n | program overview row 7; `docs/parity/textchat.md:193` | Interface language and spellcheck |
| D26 | Mature-content gate | `docs/parity/textchat.md:223` | Parity remainder |
| D27 | Hardware acceleration switch, portable mode, jump list, the rest of `shell.md`'s `later (7)` rows; stats for nerds; overlay, activity and camera `later (7)` rows | `docs/parity/shell.md:101-166`, `voice.md:44-157`, `overlay.md:104-107`, `activity.md:120-127`, `camera.md:137-139` | not settings pages: re-owned to the Parity remainder, each keeping its issue |

### 3.2 The original's user settings, tab by tab

The tabs are `ALL_TABS_DESCRIPTORS` (`SU/SettingsConstants.tsx:174-336`), which
`fluxer-core/src/settings_tabs.rs` mirrors. "Today" is the native client at d9c359caa. "v1"
is what this sub-project does with the row: **built**, **simplified** (how is in the
section named), **later** (the follow-up of §4.2), **n/a** (§4.3) or **exists**.

#### Themes and Appearance

The original moved the theme picker out of Appearance: Appearance now only links to
"Themes" (`T/appearance_tab/ThemesLinkContent.tsx:9-25`). The native client follows.

| # | Item | Where | Storage | Today | v1 |
|---|---|---|---|---|---|
| 1 | Base theme: Dark, Dark (legacy), Coal, Light, System (swatches; arrow keys cycle) | `app/theme_settings/components/ThemeSelector.tsx:82-133`, `BaseThemeSection.tsx:49-54` | account `theme` (`sch/domains/user/UserRequestSchemas.ts:334-353`; ids `const/UserConstants.ts:225-231`) | one radio, "Dark" | built (§6) |
| 2 | "Sync theme across devices" (off: this device keeps its own theme) | `BaseThemeSection.tsx:54-61`, `app/theme/state/AccountTheme.ts:21-25` | local | — | built |
| 3 | "This account": "Use the desktop app theme for this account", "Theme to edit" | `app/theme_settings/components/ThisAccountSection.tsx:87-106` | local | — | later (Multiple accounts: with one account the two profiles are the same thing) |
| 4 | "Your themes": import CSS, import folder, enable, reorder, link, export, delete | `YourThemesSection.tsx:95-684` | IndexedDB | — | later (Theme files and sharing) |
| 5 | "Colors and fonts": every one of 472 variables, with reset | `ColorsAndFontsSection.tsx`, `app/theme/variables/ThemeVariableManifest.ts:488` | written into the quick CSS | — | later (Theme files and sharing) |
| 6 | "Assets", "Desktop window" (transparent window), "Share and back up", "Quick CSS", "Trusted sites" | `AssetsSection.tsx`, `DesktopWindowSection.tsx`, `ShareAndBackUpSection.tsx`, `QuickCssSection.tsx`, `TrustedSitesSettings.tsx` | local; `POST /users/@me/themes` | — | later (Theme files and sharing) |
| 7 | Appearance → Theme: the sentence with the link to "Themes" | `ThemesLinkContent.tsx:9-25` | — | the placeholder sentence of D1 | built |
| 8 | High dynamic range: "Full dynamic range" / "Standard range" | `T/appearance_tab/AppearanceTabHdrTab.tsx:41-62` | synced `accessibility.hdr_display_mode` (54) | — | n/a: the client draws images in SDR; the section is not shown (§15 D3) |
| 9 | App zoom level: 50–200 %, step 1, reset; desktop only | `T/appearance_tab/ScalingTab.tsx:124-155`, `app/accessibility/state/Accessibility.ts:36-41` | local | — | built (§7.3) |
| 10 | Messages: "Comfy" / "Dense" | `T/appearance_tab/MessagesTab.tsx:232-287` | account `message_display_compact` | the patch field exists; nothing draws it | built (§7.1) |
| 11 | "Chat font size": 12, 14, 15, 16, 18, 20, 24 px; reset | `ScalingTab.tsx:42-104` | synced `accessibility.font_size` (12) | — | built |
| 12 | "Space between message groups": 0, 4, 8, 16, 24 px, kept per mode (16 Comfy, 0 Dense) | `MessagesTab.tsx:252-278`, `app/accessibility/state/MessageGroupSpacing.ts:3-4` | synced `message_group_spacing` (10), `compact_message_group_spacing` (60) | — | built |
| 13 | "Hide user avatars" (Dense only) | `MessagesTab.tsx:288-300` | synced `show_user_avatars_in_compact_mode` (13) | — | built |
| 14 | The live message preview above the sections | `T/AppearanceTab.tsx:113` | — | — | built (the message widget, inert) |
| 15 | Interface: channel list typing indicators (avatars / indicator only / hidden) | `T/appearance_tab/InterfaceTab.tsx:124-161` | synced `channel_typing_indicator_mode` (32) | the channel list shows no typing indicator | later (Parity remainder: the indicator itself is not built) |
| 16 | Channel list: "Show unread indicator on muted channels" | `T/appearance_tab/ChannelListTab.tsx:15-25` | synced `show_faded_unread_on_muted_channels` (51) | — | built |
| 17 | Active now: "Show active now on the home screen" | `T/appearance_tab/ActiveNowTab.tsx:10-28` | synced `privacy.show_active_now` | no Active now panel | later (Parity remainder, with the panel) |
| 18 | Streaming privacy: the switch, "Turn on automatically when OBS or XSplit is detected", four masks | `T/appearance_tab/StreamerModeTab.tsx:48-89`, `app/streamer_mode/state/StreamerMode.ts:14-113` | local | — | built (§11) |

#### Language

| # | Item | Where | Storage | Today | v1 |
|---|---|---|---|---|---|
| 19 | "Interface language": 44 locales | `T/LanguageTab.tsx:549` | account `locale` | English only; no string catalogue | later (Interface language and spellcheck) |
| 20 | "Regional format": same as language / system / a list | `LanguageTab.tsx:460-584` | account `regional_format` | — | later, with 19 |
| 21 | "Time format": Auto / 12-hour / 24-hour | `LanguageTab.tsx:596-599` | account `time_format` 0/1/2 | 24-hour in message rows, 12-hour in `<t:>` and status texts | built (§7.4) |
| 22 | "Date format": Auto / ISO 8601 / Day first / Month first | `LanguageTab.tsx:610-613` | account `timestamp_format` 0–3 | month first | built |
| 23 | Spellcheck: enable, engine, languages, personal dictionary | `LanguageTab.tsx:625-846` | synced `spellcheck` (101) | — | later (Interface language and spellcheck) |

#### Account (`account_security`), with Devices and Authorized apps nested in it

The original no longer lists "Authorized apps", "Blocked users" and "Devices" in the
navigation: they open from the Security section's "Manage" buttons
(`SU/SettingsNavigationGroups.ts:8-19`). The native client keeps its three navigation
entries (they exist, and Blocked users is built) and adds the "Manage" rows (§15 D1).

On this instance people sign in with a username (`features.account_identity`, Profile spec
§6.4) and the server sends no email (`features.emails_enabled: false` in the recorded
discovery document). That decides which rows exist: the email rows are hidden by the
original itself (`T/account_security_tab/AccountTab.tsx:77-78,106`), and the password is
changed by one request instead of the emailed-code flow.

| # | Item | Where | Server | Today | v1 |
|---|---|---|---|---|---|
| 24 | The whole tab replaced by a gate while streaming privacy hides personal information | `T/AccountSecurityTab.tsx:27-35` | — | — | built (§11) |
| 25 | "Email address" masked, "Reveal"; "Change email" (four-step flow) | `AccountTab.tsx:79-123`, `app/user/components/modals/EmailChangeModal.tsx` | `/users/@me/email-change/*` (`api/user/controllers/UserAccountController.ts:174-335`) | username and email as text, "Log out" | simplified: the masked address with "Reveal" where the account has one; no change flow (§4.3) |
| 26 | "Password", "Last changed: …", "Change password" | `AccountTab.tsx:212-240`, `PasswordChangeModal.tsx` | `POST /users/@me/password` on a username instance; `/password-change/*` on an email instance | — | built for username instances (§8.2); on an email instance the row says where to change it |
| 27 | "Recovery kit": create, create a new one (confirm), the key shown once; the "Save a recovery kit" alert | `T/account_security_tab/RecoveryKitSettings.tsx:199-306` | `GET`, `POST /users/@me/recovery-kit` (`api/user/controllers/UserAuthController.ts:150-197`) | — | built (§8.3) |
| 28 | Single sign-on "Connect" / "Disconnect" | `SsoConnectRow.tsx`, `SsoDisconnectRow.tsx` | `/users/@me/sso*` | — | n/a (§4.3) |
| 29 | Unclaimed account: "Add email", "Set password" | `AccountTab.tsx:127-176` | `POST /users/@me/claim` | — | later (Parity remainder; nobody on the instance is unclaimed *(unverified)*) |
| 30 | "Authenticator app": "Set up" (QR code, setup key, code) / "Turn off" | `T/account_security_tab/SecurityTab.tsx:339-374`, `app/auth/components/modals/MfaTotpEnableModal.tsx` | `POST /users/@me/mfa/totp/{enable,disable}` (`UserAuthController.ts:66-123`) | signing in with a TOTP code works | built (§8.5) |
| 31 | "Backup codes": "View codes", "Copy", "Regenerate" | `SecurityTab.tsx:376-400`, `BackupCodesViewModal.tsx` | `POST /users/@me/mfa/backup-codes` (`UserAuthController.ts:124-149`) | — | built |
| 32 | Passkeys: list, "Rename", "Delete" | `SecurityTab.tsx:424-467` | `GET`, `PATCH`, `DELETE /users/@me/mfa/webauthn/credentials[/:id]` (`UserAuthController.ts:381-513`) | — | built |
| 33 | "Add passkey" | `SecurityTab.tsx:402-423` | `…/credentials/registration-options`, `POST …/credentials` | — | later: needs a platform authenticator and an origin the server allows (§4.2) |
| 34 | "Require a passkey as your second factor" | `SecurityTab.tsx:471-482` | `PUT /users/@me/mfa/webauthn/two-factor` | — | not offered: the client cannot sign in with a passkey, so turning it on here could lock the user out of this client (§15 D2) |
| 35 | "Authorized apps" → "Manage": list, "View permissions", "Revoke access", revoke all | `T/AuthorizedAppsTab.tsx:79-495` | `GET /oauth2/@me/authorizations`, `POST …/revoke` (`api/oauth/OAuth2Controller.ts:350-416`) | placeholder | built (§8.7) |
| 36 | "Devices" → "Manage": current device, other devices, "Device details", revoke one, select several, "Sign out all other devices" | `T/DevicesTab.tsx:104-470` | `GET /auth/sessions`, `POST /auth/sessions/logout` (`api/auth/AuthController.ts:425-469`) | placeholder | built; the Shift+X selection mode simplified to check boxes (§8.4) |
| 37 | "Disable account" | `T/account_security_tab/DangerZoneTab.tsx:246-261` | `POST /users/@me/disable` (`UserAccountController.ts:927-954`) | — | built (§8.6) |
| 38 | "Delete account", the owned-communities warning, "within 14 days" | `DangerZoneTab.tsx:222-277`, `AccountDeleteModal.tsx:21-89` | `POST /users/@me/delete` (`UserAccountController.ts:955-983`) | — | built |
| 39 | "Blocked users" | `T/BlockedUsersTab.tsx` | — | built (Daily use 33) | exists |

#### Privacy (`privacy_safety`)

| # | Item | Where | Storage / server | Today | v1 |
|---|---|---|---|---|---|
| 40 | "Who can see your full profile": friends and all communities / small communities only / friends only | `T/privacy_safety_tab/ProfilePrivacyTab.tsx:78` | account `profile_privacy` 0/1/2 | placeholder | built |
| 41 | Friend requests: "Everyone", "Friends of friends", "Community members" | `T/privacy_safety_tab/ConnectionsTab.tsx:303-318` | account `friend_source_flags` | placeholder | built |
| 42 | "Review who can message you" alert and the privacy setup modal | `ConnectionsTab.tsx:192-222` | account `privacy_setup_version` | — | later (Parity remainder): the page itself is the review |
| 43 | "Allow direct messages from community members", with "apply to all communities / new only" | `ConnectionsTab.tsx:94-191,242-265,340` | account `default_guilds_restricted`, `restricted_guilds` | per-community switch exists in the guild menu *(unverified)* | built |
| 44 | "Allow direct messages from community bots" | `ConnectionsTab.tsx:266-294,349` | `bot_default_guilds_restricted`, `bot_restricted_guilds` | — | built |
| 45 | Incoming calls: "Allowed callers" (four choices), the two custom switches, "Receive calls silently" | `T/privacy_safety_tab/CommunicationTab.tsx:96-217` | account `incoming_call_flags` | — | built |
| 46 | Group chats: "Allowed invites" and the two custom switches | `CommunicationTab.tsx:233-256` | account `group_dm_add_permission_flags` | — | built |
| 47 | "Share your voice activity with friends" (once per 24 hours, confirm) | `T/privacy_safety_tab/ActiveNowTab.tsx:111-151` | `PUT /users/@me/settings/voice-activity-sharing` (`UserAccountController.ts:769`) | — | built |
| 48 | Game activity | — (Flaxative addition) | local | built (sub-project 12) | exists |
| 49 | Sensitive content: three Show / Blur / Block choices, the iOS switch, the age range row | `T/privacy_safety_tab/SensitiveContentTab.tsx:209-328`, `AgeRangeSection.tsx` | account `sensitive_content_*` | the client blurs nothing and has no mature-content gate | later (Parity remainder, with the gate; a switch that does nothing here would mislead) |
| 50 | "Export my data": the wizard, the status line, "Download export" | `T/privacy_safety_tab/DataExportTab.tsx:88-171`, `data_request_modal/DataRequestModal.tsx` | `/users/@me/harvest*` (`api/user/controllers/UserContentController.ts:191-333`) | — | built (§9.3) |
| 51 | "Delete my messages": the same wizard | `T/privacy_safety_tab/DataDeletionTab.tsx:37`, `DataRequestModal.tsx` | `POST /users/@me/messages/bulk-delete-mine` (`UserAccountController.ts:1295-1328`) | — | built (§9.4) |

#### Accessibility

| # | Item | Where | Storage | Today | v1 |
|---|---|---|---|---|---|
| 52 | "Saturation" 0–100 | `T/accessibility_tab/VisualTab.tsx:101-110` | synced `saturation_factor` (1) | tokens are generated at factor 1 | built (§10.1) |
| 53 | "Always underline links" | `VisualTab.tsx:124` | synced (2) | — | built |
| 54 | "Dim strikethrough text" | `VisualTab.tsx:130` | synced (62) | — | built |
| 55 | "DM message previews": all / unread only / none | `VisualTab.tsx:141` | synced `dm_message_preview_mode` (48) | DM rows show no preview *(unverified)* | built |
| 56 | "Announce new messages" (screen readers) | `T/AccessibilityTab.tsx:225` | synced (58) | no accessibility tree | later (Keyboard: with screen-reader support) |
| 57 | Text to speech: speed, "Natural voice", "Narrator voice", "Play sample" | `AccessibilityTab.tsx:278-312`, `T/accessibility_tab/NaturalVoiceSettings.tsx` | synced `tts_rate` (50); local | no speech at all | later (Read aloud) |
| 58 | "Show focus ring on chat text area" | `T/accessibility_tab/KeyboardTab.tsx:29` | synced (5) | — | built |
| 59 | "Escape key exits keyboard mode", "Show context menu keybinds" | `KeyboardTab.tsx:35-41` | synced (7, 52) | no keyboard mode; menus show no keybinds | later (Keyboard) |
| 60 | "Confirm before starting calls" | `KeyboardTab.tsx:47` | synced (53) | calls start at once | built |
| 61 | "Join P2P calls without asking" | `KeyboardTab.tsx:53` | synced `voice_prompts` | no P2P calls | n/a |
| 62 | "Play animated emojis" | `T/accessibility_tab/AnimationTab.tsx:169` | account `animate_emoji` | honoured; the switch lives in Chat *(unverified where)* | built (the switch here; one source) |
| 63 | "Automatically play GIFs when Fluxer is focused" | `AnimationTab.tsx:176` | account `gif_auto_play` | honoured (`settings.toml:112`), no switch | built |
| 64 | "Play GIFs in the GIF picker" | `AnimationTab.tsx:187` | synced `animate_gif_picker` (68) | — | built |
| 65 | "Sticker animations": always / on interaction / never | `AnimationTab.tsx:221` | account `animate_stickers` | patch field exists | built |
| 66 | "Sync reduced motion setting with system", "Reduce motion" | `T/accessibility_tab/MotionTab.tsx:50-57` | local | — | built (§10.2) |
| 67 | "Stay fully interactive when unfocused" | `MotionTab.tsx:65` | synced (56) | GIFs stop when the window loses focus | built |
| 68 | "Enable text selection" (Advanced) | `T/advanced_settings_tab/AdvancedAccessibilityControls.tsx:65-77` | synced | text is selectable (Text selection spec) | n/a: always on here |
| 69 | "Enable video seek thumbnails", "Smooth scrolling", "Use autoscrolling" (Advanced) | `AdvancedAccessibilityControls.tsx:92-157` | local / Electron | — | later (Parity remainder) |

#### Advanced, Chat, Notifications, Shortcuts, Desktop

Only the rows that are not `done` in `docs/parity/settings.toml`.

| # | Item | Where | Storage | v1 |
|---|---|---|---|---|
| 70 | "Developer mode" | `T/advanced_settings_tab/AdvancedClientDeveloperControls.tsx:7-19` | account `developer_mode` | built: the switch, the two Developer tabs appearing with it, "Copy build info", "Copy voice diagnostics", "Copy device ID" (§12); the "Debug …" dialogs later |
| 71 | "Hide messages from blocked users" | `app/messaging/utils/MessageGroupingUtils.ts:171` | local | built |
| 72 | "Send file messages in order" | `app/messaging/commands/MessageCommands.tsx:707-736` | synced `sequential_file_send` | built |
| 73 | "Voice channel join behavior": require double-click; confirm before joining | `T/advanced_settings_tab/AdvancedAppearanceControls.tsx:82-101` | synced | built |
| 74 | "Keyboard hints" (tooltips show shortcuts) | `AdvancedAppearanceControls.tsx:69-80` | synced `hide_keyboard_hints` | built |
| 75 | "Enable favorites" and the Favorites space | `AdvancedAppearanceControls.tsx:103-114`, `app/messaging/state/Favorites.ts` | synced | later (Parity remainder) |
| 76 | "Show Neko", "Keep Neko still" | `AdvancedAppearanceControls.tsx:43-67` | local | later (Parity remainder) |
| 77 | "Show help center button", "Show download button", "Show Plutonium button" | `AdvancedAppearanceControls.tsx:116-153` | synced / local | n/a: the client has none of the three buttons |
| 78 | "Use Fluxer Sans on Windows" | `AdvancedAppearanceControls.tsx:30-41` | local | n/a: the client always draws Fluxer Sans (§15 D4) |
| 79 | "Unread badge customization" | `T/advanced_settings_tab/AdvancedExperimentalControls.tsx:13-24` | local; `unread_badges` in guild settings | later (Parity remainder) |
| 80 | "Emoji and sticker cloning shortcuts" | `app/ui/action_menu/items/CloneExpressionMenuItem.tsx:31-45` | local | later (Parity remainder) |
| 81 | Search engines, translators, reverse image search | `T/chat_settings_tab/SearchEnginesTab.tsx` | local; default synced | later (Parity remainder) |
| 82 | "Show new device alerts", "Connection volume controls", the Entrance sound section's rest | `T/advanced_settings_tab/AdvancedVoiceControls.tsx` | local | owner 2, issue #142: not this sub-project |
| 83 | "Hardware acceleration", "Use native title bar" | `T/advanced_settings_tab/AdvancedDesktopControls.tsx:149-250` | Electron | later (D27, D14) |
| 84 | Notifications → Text-to-speech; custom sounds and per-sound volume | `T/notifications_tab/TextToSpeech.tsx`, `NotificationsTabSounds.tsx:340-430` | synced / local | later (Read aloud; D15) |
| 85 | Shortcuts: rebinding every command, "Disable built-ins", "Sync keybinds" | `T/keybinds_tab/*`, 108 commands in `app/input/input_keybind/KeybindCommands.ts` | local; synced `keybinds` | later (Keyboard, #937) |

#### The other tabs

| # | Tab | Where | v1 |
|---|---|---|---|
| 86 | Profile (`my_profile`) | Profile spec | exists; its `later` rows are D20 |
| 87 | Connections (`linked_accounts`): Bluesky, instance providers, domains | `T/LinkedAccountsTab.tsx`, `api/connection/ConnectionController.ts` | later (Parity remainder): on this instance only domain verification is on offer (§4.3) |
| 88 | Fluxer Plutonium, Subscriptions, Payments, Gifts, Operator Pass | `T/PlutoniumTab.tsx`, `SubscriptionsTab.tsx`, `PaymentsTab.tsx`, `GiftInventoryTab.tsx`, `OperatorPassTab.tsx` | n/a (§4.3): hidden |
| 89 | Applications | `T/applications_tab/*`, `api/oauth/OAuth2ApplicationsController.ts:58-178` | later (Parity remainder) |
| 90 | Embed debugger, Design system (developer mode only) | `T/EmbedDebuggerTab.tsx`, `T/component_gallery_tab/` | later (Parity remainder); the navigation hides both without developer mode, as the original (`app/user/components/modals/UserSettingsModal.tsx:48-56`) |

## 4. Scope

### 4.1 In scope

The rows marked **built** or **simplified** in §3.2: 50 rows. In one line each, in rank
order:

1. Themes → Base theme (5 themes) and "Sync theme across devices"; the UI themable at run
   time (rows 1, 2, 7).
2. Appearance → Messages, App zoom level, Channel list (rows 9–14, 16) and Language → Time
   format, Date format (rows 21, 22).
3. Account → Sign-in details, Security, Danger zone, with Devices and Authorized apps (rows
   24–27, 30–32, 35–38).
4. Privacy → Profile privacy, Friend requests, Direct messages, Incoming calls, Group
   chats, Activity sharing, Data export, Data deletion (rows 40, 41, 43–47, 50, 51).
5. Accessibility → Visual, Keyboard (two switches), Animation, Motion (rows 52–55, 58, 60,
   62–67).
6. Appearance → Streaming privacy (rows 18, 24).
7. Advanced → developer mode, hide blocked messages, ordered file sends, voice join
   behaviour, keyboard hints (rows 70–74).
8. Typed settings (D5).

### 4.2 Split out

Each is its own sub-project with its own spec. The numbers are a proposal (the overview
stops at 12); the parity task of this plan re-owns the rows to them (§14).

**13 — Pop-out windows.** "Pop out video", "Pop out user", "Pop out stream", "Pop out
call" and the voice popout (#994, #182). Not a setting. It needs the multi-window shell
used for more than one kind of window: a second `iced::daemon` window that owns a video
widget, its own close and focus rules, where the stream goes when the window closes, and
window placement on three windowing systems, each checked in a private display. Large and
independent of everything here.

**14 — Multiple accounts.** "Switch accounts", a second keyring entry, a session per
account, per-account local settings, and the Themes tab's "This account" section, which
only means something with two accounts. It touches the session, the persistence layer and
every runtime that holds a token; mixing it with the password change of this sub-project
(which also replaces a token) would put two rewrites of the same code in flight at once.

**15 — Voice messages.** Recording from the composer (`app/channel/components/VoiceMessageRecorder.tsx`,
`app/voice/components/VoiceMessageComposerModal.tsx`), the waveform, the upload with
`MessageFlags.VOICE_MESSAGE` and one audio attachment carrying `duration` and `waveform`
(`api/channel/services/message/MessageValidationService.ts:227-273`), the limit
`max_voice_message_duration`. It opens the microphone outside a call, needs an encoder path
the client does not have for files (Opus in Ogg), and its tests need the null audio host.
A chat feature with an audio pipeline, not a settings page. *Amended 2026-12-04: the voice message file is AAC in .m4a; see the voice messages spec (`2026-12-04-fluxer-native-voice-messages-design.md`, §0, Q2).*

**16 — Read aloud.** "Speak message", `/tts`, automatic narration, the Accessibility tab's
speed, "Natural voice" and "Narrator voice", and Notifications → Text-to-speech (#928).
The fork's Kokoro model is 82 M parameters behind an ONNX runtime, with a download, a
cache and a voice list; the system voice is a different API on each OS. The settings are
three controls on top of an engine that does not exist yet.

**17 — Interface language and spellcheck.** The client has no string catalogue: every
string is a literal copied from the original's English source. Translating means
extracting several thousand strings, loading the original's catalogues (44 locales),
plural and number rules, regional formats, right-to-left layout for `ar` and `he`, and
fonts that cover the scripts. Spellcheck goes with it because it needs the same per-locale
data (Hunspell dictionaries) and a text input that can draw squiggles.

**18 — Theme files and sharing.** What replaces custom CSS. The web client's themes are
CSS strings applied to a DOM; an iced application has no selectors, no cascade and no
stylesheet, so a theme written for the original cannot be applied here and never will be.
What does carry over is the part of a theme that is data: the original's own "Colors and
fonts" editor stores its changes as `:root { --name: value; }` declarations inside the
quick CSS (`T/appearance_tab/theme/ThemeUtils.ts:6-60`), over the same variable names the
native tokens are generated from. The proposal: a Flaxative theme is a file holding only
such declarations for colour variables (a strict subset of CSS, so the same file also works
in the web client) with the original's header comment (`@name`, `@author`, …,
`app/theme_settings/utils/ThemeCssUtils.ts:100-148`); the client reads the colour
variables it knows and ignores everything else, by design and visibly ("12 colours applied,
selectors ignored"). On top of that: a folder of theme files, "Your themes" with enable and
order, a colour editor over the tokens, reading the account's synced quick CSS for its
variables, theme links (`POST /users/@me/themes`, the CSS fetched from the media endpoint),
the tray's kill switch, and the transparent window and custom title bar. This sub-project
builds the prerequisite (tokens chosen at run time, §6) and stops there: the file format
is a product decision that deserves the owner's review by itself (§18 Q2).

*Amended 2026-12-23, approved by Lara (co-owner): a theme file is the original's own CSS, not
a subset of it. iced still has no selectors and no cascade, so Flaxative brings both: a
bounded engine in `flaxative-core` (`theme_css`) parses the file, resolves the cascade,
variables and conditions, and matches the selectors against a declared tree of the native
parts, which carry the original's `data-flx` values and module class names. The result
drives native styles and layout; there is no WebView. It is not arbitrary CSS: a rule for a
part that is not declared is listed in a coverage report as unsupported. Importing a theme
makes no request, a remote picture or video is downloaded only when the user asks for it (§6.3),
and a theme stays on this machine (it is not written to the account's synced quick CSS).*

**19 — Keyboard.** Rebinding all 108 commands with "Disable built-ins" and sync (#937),
message keyboard mode and Shift+F10, the two Accessibility switches that depend on it, and
screen-reader announcements. It is a focus model for message rows first and a settings
page last.

**20 — Parity remainder.** What is left of the long tail once the above are named: the
Favorites space, guild folders, per-community profiles with time zone and badges (#1092,
#1094, #1095), the Active now panel and its switch, channel-list typing indicators, the
sensitive-content filters with the mature-content gate, connections, registering a passkey
(a CTAP or platform authenticator, and an origin in the server's
`auth.passkeys` allow-list, `api/auth/AuthMfa.ts:232-286`), claiming an account, search
engines and translators, applications and bots, the embed debugger and design system, the
"Debug …" dialogs, unread badge customization, custom notification sounds, Neko, stats for
nerds, and the `later (7)` rows of the shell, overlay, activity and camera lists. It is to
be split again when the owner picks from it.

### 4.3 Not applicable on this instance

Verified against the recorded discovery document (`fixtures/rest/well_known.json`:
`self_hosted: true`, `stripe_enabled: false`, `emails_enabled: false`, `sso.enabled:
false`, `services.bluesky_enabled: false`, no `connection_providers`, no
`premium_enabled`) and the server and client rules that read those fields.

| Item | Why |
|---|---|
| Fluxer Plutonium, Gifts, Subscriptions, Payments tabs | `shouldShowPremiumFeatures()` = `!isSelfHosted() \|\| premiumEnabled` (`app/premium/utils/PremiumUtils.ts:21-26`); a missing `premium_enabled` reads as `!self_hosted` (`app/app/state/RuntimeConfigSnapshot.ts:272-273`). The original hides all four; the server answers 404 on the gift and billing routes (`api/middleware/BillingRouteAvailability.ts:8-15`, `api/stripe/StripeController.ts:55,185-237`) |
| Operator Pass tab, donations, billing documents | `isOperatorPassAvailable()` = not self-hosted (`app/premium/utils/OperatorPassUtils.ts:45`); the controllers are not registered on a self-hosted server (`api/app/ControllerRegistry.ts:91-97`) |
| Gift links `gift/<code>` (D4) | the original's route answers "not found" and its deep link is ignored without premium features (`fluxer_app/src/app/router/routes/AuthRoutes.tsx:178-185`, `app/navigation/utils/DeepLinkUtils.ts:154-156`) |
| Premium upsells and gates | every user is premium on a self-hosted server in mode `everyone`: `checkIsPremium()` (`api/user/UserHelpers.ts:200-203`) adds the `premium` trait (`api/user/UserMappers.ts:143-144`). The client already reads entitlements from the limit document |
| Email change, email verification, emailed codes (rows 25, 29) | `emails_enabled: false`; on a username instance the routes refuse (`RequireEmailAccountIdentity`, `api/middleware/AccountIdentityMiddleware.ts:13-26`) |
| Single sign-on rows (row 28) | `sso.enabled: false`; the original hides "Connect" in the desktop app anyway (`T/account_security_tab/SsoConnectRow.tsx:370`) |
| Bluesky and provider connections (row 87) | `bluesky_enabled: false`, no providers; only domain verification remains, which is why Connections is not ranked in |
| Age range row, iOS switch (row 49) | attestation is not available on a self-hosted server (`api/user/controllers/UserAgeRangeController.ts:75-110`) |
| HDR, "Use Fluxer Sans on Windows", the three guild-rail buttons, P2P calls, text selection switch | no counterpart in the native client (rows 8, 61, 68, 77, 78) |

The four billing tabs and Operator Pass leave the native navigation whenever the discovery
document says what this one says, by the original's own rule, and come back on an instance
that sets `premium_enabled`; there they stay placeholders owned by 20. The "Billing" group
heading disappears with its last tab.

## 5. Architecture

No new crate. One new dependency, named by the task that adds it: `qrcode` (pure Rust,
MIT OR Apache-2.0) for the authenticator set-up (§8.5, §18 Q5). `fluxer-core` stays free of
I/O, clocks and randomness: the TOTP secret is generated by the runtime.

| Crate | Gains | I/O |
|---|---|---|
| `fluxer-proto` | typed members of `UserSettings` and `UserSettingsPatch` (§5.1); `prefs::Accessibility` and `prefs::Privacy` blocks with every unknown member kept; the account, security, session, authorization, harvest and bulk-delete types; bit sets (`FriendSourceFlags`, `IncomingCallFlags`, `GroupDmAddFlags`); fixtures | none |
| `fluxer-api` | `account.rs`, `sessions.rs`, `mfa.rs`, `data_requests.rs`: one function per route of §8 and §9 | HTTP |
| `fluxer-core` | `settings/` (`appearance`, `accessibility`, `privacy`, `account`, `security`, `data_requests`, `streamer`, `local`): state, rules, the write queue; `selectors::settings_pages`; `UserAction::Settings`, `ApiRequest`/`ApiResult` variants; `admin::sudo` learns a third owner; `time::format` | none |
| `fluxer-ui` | `theme::Theme` built from a token set chosen at run time; `screens/settings/{themes,appearance,language,account,security,devices,authorized_apps,privacy,data_request,accessibility,streamer}.rs`; the modals; the message list's dense layout; goldens in two themes | only the sanctioned services (file dialog for nothing here; the clipboard through iced) |
| `fluxer-platform` | `streamer::CaptureAppDetector` (trait, a back end over the process list reader of `games`, a fake); `appearance::system_scheme` if iced's own report is not enough (§6.3) | process list, behind the forbid switch |
| `apps/fluxer` | `account_rt.rs` (carries out the account and security requests, swaps the token, generates the TOTP secret), `settings_rt.rs` (the settings write queue, data requests), `streamer_rt.rs` (the capture-app detector thread) | HTTP, keyring |
| `fluxer-devserver` | the routes of §8 and §9, `USER_SETTINGS_UPDATE` on a settings write, sessions, a TOTP it can verify, harvest states, scenario `settings` | — |
| `xtask` | `gen-theme` emits four token sets; `parity-check` accepts owners 13–20 and the new list | — |

### 5.1 Typed settings

`UserSettings` stays a wrapper over the JSON it was given, so that a member this client
does not know survives being stored and compared; what changes is that every member the
client reads has a typed accessor with the server's default, and every member it writes is
a member of `UserSettingsPatch`. "Full typing" (D5) means: no caller outside
`fluxer-proto` indexes the JSON by name. A test lists the members of the server's schema
(`sch/domains/user/UserRequestSchemas.ts:347-463`) and fails when one has neither an
accessor nor a line in an explicit "not read by this client" list.

Members added, with range and default (`api/models/UserSettings.ts:186-257`):

| Member | Type | Default |
|---|---|---|
| `theme` | `dark`, `dark_legacy`, `coal`, `light`, `system`; anything else reads as `dark` | `dark` |
| `time_format` | 0 auto, 1 twelve-hour, 2 twenty-four-hour | 0 |
| `timestamp_format` | 0 auto, 1 ISO 8601, 2 day first, 3 month first | 0 |
| `developer_mode` | bool | false |
| `profile_privacy` | 0, 1, 2 | 0 |
| `friend_source_flags` | bits 1 mutual friends, 2 mutual communities, 4 no relation (`const/UserConstants.ts:308-312`) | 1 \| 2, plus 4 for an adult |
| `incoming_call_flags` | bits 1 friends of friends, 2 community members, 4 everyone, 8 friends only, 16 nobody, 32 silent (`UserConstants.ts:318-325`) | 8 |
| `group_dm_add_permission_flags` | the same bits without 32 (`UserConstants.ts:334-340`) | 8 |
| `default_guilds_restricted`, `bot_default_guilds_restricted` | bool | `!adult`, false |
| `restricted_guilds`, `bot_restricted_guilds` | lists of ids | empty |
| `default_share_voice_activity` | bool, read only (written by its own route) | true |
| `animate_emoji`, `gif_auto_play`, `animate_stickers`, `message_display_compact` | exist in the patch; gain accessors | true, true, 0, false |

Not read by this client, listed in the test: `locale`, `regional_format`, `guild_folders`,
`flags`, the three `sensitive_content_*`, `allow_mature_content_on_ios`,
`privacy_setup_version`, the three staff-only members.

### 5.2 Synced preferences

`fluxer_proto::prefs` today rewrites only the top-level fields it owns and copies the rest
byte for byte. The accessibility settings live one level down, in
`SyncedPreferences.accessibility` (field 1, `proto/accessibility.proto`), which holds about
seventy members of which this client will own fifteen. The block therefore gets the same
treatment one level down: decoded into a struct that keeps the bytes it came from, and
re-encoded by replacing only the members whose value changed, every other member (known to
this client or not) copied in place. The invariant `encode(decode(x)) == x` extends to the
block, and a property test changes one member at a time and asserts every other byte.

Members owned (number in `accessibility.proto`): `saturation_factor` 1,
`always_underline_links` 2, `show_textarea_focus_ring` 5, `message_group_spacing` 10,
`font_size` 12, `show_user_avatars_in_compact_mode` 13, `dm_message_preview_mode` 48,
`show_faded_unread_on_muted_channels` 51, `confirm_before_starting_calls` 53,
`stay_interactive_when_unfocused` 56, `compact_message_group_spacing` 60,
`dim_strikethrough_text` 62, `animate_gif_picker` 68, `sequential_file_send`,
`hide_keyboard_hints`, `voice_channel_join_requires_double_click`,
`confirm_before_joining_voice_channels` (the last five numbers are read from the proto by
the task; they were not collected here *(unverified)*). Enum members follow the original's
reading of "unspecified" (`app/accessibility/state/Accessibility.ts:655-678`).

A write is a full replacement guarded by `synced_preferences_base_hash` (the SHA-256 of
the bytes the write was based on); a stale hash fails with `SYNCED_PREFERENCES_CONFLICT`
(`UserRequestSchemas.ts:444-454`, `api/user/services/UserAccountSettingsService.ts:295-303`).
The existing conflict handling (rebuild on the newest snapshot, send again) is reused, not
rewritten. The snapshot is capped at 512 KiB decoded
(`sch/domains/user/SyncedPreferencesCodec.ts:14-15`).

### 5.3 The write queue

`PATCH /users/@me/settings` is limited to 20 requests per 10 seconds
(`api/rate_limit_configs/UserRateLimitConfig.ts:119-122`), and a slider can produce that in
one drag. Rules, each a reducer test:

- A change is applied to the store at once (the UI never waits) and queued. The queue holds
  at most one pending patch: later changes merge into it, member by member.
- One request is in flight at a time. The pending patch is sent when the previous answer
  arrives, and never sooner than 500 ms after the previous send.
- A slider sends on release, not while it moves; its preview is local.
- The answer and `USER_SETTINGS_UPDATE` replace the store's copy except for members that
  still have a pending change.
- A refusal restores the members of that request from the server's copy, shows the
  server's message as a toast, and keeps later pending changes.
- Synced-preferences members travel in the same queue but as one `synced_preferences`
  member built at send time from the newest snapshot.

### 5.4 Local settings

New tables of `settings.toml`, each with a `stored()` key list as the existing ones:
`[appearance]` (`zoom` 50–200, `theme_sync` true, `local_theme`), `[accessibility]`
(`sync_reduced_motion` true, `reduced_motion` false), `[chat]` gains
`hide_blocked_messages` false, `[streamer]` (`enabled` false, `auto_enable`,
`hide_personal_information` true, `hide_invite_links` true, `disable_sounds` true,
`disable_notifications` true). Values out of range are clamped on load; a file from before
this sub-project has none of the tables and reads as the defaults.

## 6. Themes

### 6.1 Where the colours come from

`cargo xtask gen-theme` today reads the `:root, .theme-dark` block of the original's
generated `color-system.css` and writes one constant, `DARK`. The generator
(`fluxer_app/scripts/GenerateColorSystem.ts:858-863`) writes three more blocks after it —
`.theme-light`, `.theme-coal`, `.theme-dark_legacy` — each a partial set of overrides (73,
41 and 24 named tokens plus scales, against 120 in the root). `gen-theme` learns to layer
each block over the root and emit `LIGHT`, `COAL` and `DARK_LEGACY` with the same fields,
plus the small `.theme-light` block of `globals.css` (`:350-362`). The generated CSS is not
committed in the original (`.gitignore:33`); as today, `gen-theme` needs a checkout in
which the original's generator has run, and stops with the existing message otherwise. As
a cross-check that needs no generated file, the task compares the emitted `DARK` and
`LIGHT` colours with the committed tables `THEME_DARK_DEFAULT_VARIABLE_VALUES` and
`THEME_LIGHT_DEFAULT_VARIABLE_VALUES` (`app/theme/variables/ThemeVariableManifest.ts:1438,1913`).

Saturation (row 52) multiplies the saturation of every `hsl()` colour whose source has
`calc(N% * var(--saturation-factor))`. `gen-theme` evaluates it at factor 1 today. It
additionally emits, per colour, whether the factor applies, and `Tokens::with_saturation(f)`
recomputes those colours at run time (HSL in, sRGB out, the conversion `gen-theme` already
has, moved to where both can use it).

### 6.2 The UI stops assuming one palette

Measured at d9c359caa in `crates/fluxer-ui/src`: `Theme` already carries a token set and
every widget style takes `&Theme` — but `Theme::DARK` is the only value, `app.rs:314`
returns it unconditionally, 41 places in 32 files read `DARK.colors` directly, and about
146 colour literals stand outside `tokens.rs`. Spacing, radii and layout (127 uses of
`DARK.spacing` and the like) do not differ between themes and stay.

- `Theme` becomes `{ tokens: Tokens (by value: saturation changes them), id: ThemeId }`
  with `Theme::for_choice(ThemeId, saturation)`; `Base::mode` answers light for Light.
- The application's theme function returns the theme held in the UI's state, recomputed
  when the choice, the system scheme or the saturation changes.
- Every `DARK.colors` use becomes a read from the theme the widget is drawn with (style
  closures already receive it; `view` code that picks a colour by hand moves the pick into
  a style function).
- Every colour literal is one of: a token (replace), a colour that is deliberately the
  same in every theme (status green, the update dot, pure black letterboxing behind video,
  brand colours) — those move to named constants in `theme::palette` with a comment saying
  why — or a derived colour (`mix`), which derives from the current theme.
- A test walks the crate's sources and fails on `DARK.colors` and on colour literals
  outside `theme/`; it is the guard that keeps the next sub-project from undoing this.
- The overlay (iced's software renderer, its own window) and the tray take the theme the
  main window has. The video widget's letterbox and the screen-share picker's thumbnails
  are theme-independent by design.

### 6.3 The choice

`ThemeId` = Dark, DarkLegacy, Coal, Light, System. System resolves to Dark or Light from
the desktop's colour scheme, live. iced reports the scheme to the application
(`Base::default(preference: Mode)` exists in the pinned version; whether it also reports
changes while running is read by the task at the pinned version); if it does not, on Linux
the scheme is read from the settings portal's `org.freedesktop.appearance color-scheme`
value and its change signal over D-Bus — a read of a setting, not a dialog — and on
Windows from `AppsUseLightTheme`. The effective theme is a pure function
`effective(choice, system) -> ThemeId` in `fluxer-core`, tested without a desktop.

Storage follows the original's account profile (`app/theme/state/AccountTheme.ts`): with
"Sync theme across devices" on (the default) the choice is the account's `theme`, written
through the queue and followed when `USER_SETTINGS_UPDATE` brings another device's choice;
off, the choice is `[appearance] local_theme` and the account's member is neither written
nor followed.

The page is the original's swatch row with its five tooltips. Under it, in place of "Your
themes" and the sections after it, one line: "Custom themes are not available in Flaxative
yet." (new string; §18 Q2).

*Amended 2026-12-24 (§4.2):* where the client can keep a theme, "Custom theme" takes that
line's place: import a CSS file, turn it on and off, remove it, choose the files that stand in
for its pictures and fonts, and read how many of its rules are drawn, approximated or not
supported. The files are kept in the configuration directory's `themes`, never in the account.
`--no-custom-theme` starts the client without it, and so does a start after one that did not
finish with it; the page then only turns it off or removes it. The tray has "Turn off custom
theme" while one is worn.

A picture the theme links to has a "Download" button naming its host. A press makes one request
and keeps the file like a chosen one; there is no standing permission. The request is HTTPS
only, goes to a public address on the theme's own host, carries no cookie, token or referrer,
and stops at 100 MiB. A video plays looped, muted and without an audio output, and stands still
while the window is hidden or unfocused or motion is reduced. Of an animated GIF or WebP only
the first frame is shown.

The options a theme declares are controls under it; changing one never rewrites the imported
file. `backdrop-filter: blur()` blurs what is behind a popup: the window's renderer draws its
layers so far into a texture of the client's own, which is blurred and drawn under the popup.
It takes iced's renderer as it is, and draws the window once more for each popup shown. Without
a GPU the popup gets a denser background instead. Other filters, and a blur behind a part that
is not a popup, are listed as not supported.

## 7. Message display, zoom, time

### 7.1 Comfy and Dense

The message list gains the original's dense layout: one line per message with the time
before the name, no avatar column unless "Hide user avatars" is off, the group spacing of
its own member. The metrics come from the original's `message-layout.css` variables and
the Dense rules of `Message.module.css`; the task records them. Group spacing and font
size are inputs of the list's layout, so changing them invalidates the cached row heights
once, not per frame.

"Chat font size" scales message text only (the original sets `--font-size` on the message
body, `app/theme/hooks/useThemeCssVariables.ts:32-37`): content, embeds' text, code
blocks; not names of channels or the composer's chrome.

### 7.2 The preview

The Appearance page shows three sample messages through the real message widget with the
current settings, inert (no hover bar, no menus), as the original (`T/AppearanceTab.tsx:113`).

### 7.3 Zoom

The original scales its root font size (`fluxer_app/src/app/globals.css:364-376`). The
native equivalent is the window's scale factor: zoom × the monitor's own factor. Values
50–200, the slider's marks at 25 % steps, Ctrl + and Ctrl − in 10 % steps, Ctrl 0 resets
(`Accessibility.ts:124-132`). Stored in `[appearance] zoom`, this machine only, as the
original. The overlay keeps its own size setting and does not follow the zoom. Whether the
pinned iced applies a changed scale factor to an open window without recreating it is read
by the task; if not, the task stops and asks.

### 7.4 Time and date

One module, `fluxer_core::time::format`, replaces the hand-written formatting at each site
(found today in `fluxer-ui/src/widgets/rich_text/ast_to_spans.rs:453-479`,
`widgets/message_list/dividers.rs:128`, `fluxer-core/src/notif_settings.rs:969`,
`presence.rs:1091`, and the message rows). Inputs: the two account members. "Auto" has no
locale to follow in an English-only client: it means 12-hour and month first, the
original's result for `en-US` (§15 D5). The page shows the original's sample line for each
choice.

## 8. Account

### 8.1 The identity check

Every request below marked **sudo** may be refused with 403 `SUDO_MODE_REQUIRED` and is
then held, asked for and re-sent by `admin::sudo`, which gains a third owner
(`settings::account`) beside the community settings and the username change. Facts the
existing module already implements and that this sub-project relies on: the proof travels
in the JSON body (`password`, or `mfa_method` with `mfa_code`;
`sch/domains/auth/AuthSchemas.ts:159-176`); an account with an authenticator app is asked
for a code, never the password (`api/auth/services/SudoVerificationService.ts:86-119`); a
success may return `X-Fluxer-Sudo-Mode-JWT`, good for five minutes
(`api/auth/services/SudoModeService.ts:15-26`), which the runtime keeps and the store only
knows the expiry of; three routes never return one (disable, the password route, passkey
registration options).

New here: after turning two-factor on or off the runtime drops its sudo token, as the
original (`app/auth/commands/MfaCommands.ts:106`), because the account's methods changed.

### 8.2 Change password (username instance)

`POST /users/@me/password` (`UserAccountController.ts:565-604`,
`UserRequestSchemas.ts:209-213`), **sudo**, 10 per minute.

- Body: `new_password`, 8 to 256 characters (`sch/primitives/UserValidators.ts:115-120`).
  The modal asks for the new password twice and checks they match and are at least 8; the
  original's field also caps at 128, the native field at 256, the server's own limit.
- The server ends every other session, deletes the recovery kit
  (`UserAccountController.ts:593`) and answers `{token, auth_session_id_hash}`.
- The client must then replace its token everywhere, in this order, and a failure at any
  step leaves the user signed in with the new token: (1) the API client, (2) the keyring
  entry, (3) the gateway — which the server has just disconnected for the old session —
  reconnects and identifies with the new token. This is the reason the Account tab was
  kept out of the Profile slice (#1101). The runtime does it in one function; the store
  sees `ApiResult::PasswordChanged` carrying nothing but the fact.
- Because the kit is deleted, the success state says so and offers "Create recovery kit".
- On an email instance (`account_identity` not `username`) the row shows "Last changed"
  and the sentence "Change your password in the web app." (new string) with no button: the
  emailed-code flow is not built.

### 8.3 Recovery kit

`GET /users/@me/recovery-kit` → `{has_recovery_kit, created_at}` (20 per minute);
`POST` → `{recovery_key, created_at}`, **sudo**, 6 per minute
(`UserAuthController.ts:150-197`). The key is 20 random bytes shown as groups of four
(`const/RecoveryKeyUtils.ts:50-53`) and exists only in that answer. The modal shows it
with "Copy" and requires a tick ("I saved it") before closing; the key lives in the
modal's state as a secret and is dropped on close. Creating a new kit asks first ("Create
a new recovery kit?"). Shown only on a username instance, as the original
(`AccountTab.tsx:74`).

### 8.4 Devices

`GET /auth/sessions` (40 per 10 s) → sessions of `{id_hash, client_info {platform, os,
browser, device, location {city, region, country}}, masked_ip, approx_last_used_at,
current}` (`AuthSchemas.ts:292-318`). `POST /auth/sessions/logout` with
`session_id_hashes` (at most 100), **sudo**, 20 per 10 s. There is no "all others" route:
the client sends every hash that is not the current one (`T/DevicesTab.tsx:363-374`).

The page: "Current device", "Other devices", "Device details", a check box per other
device with "Sign out N devices", and "Sign out all other devices" when there is more than
one. The list is fetched when the page opens and after a sign-out; it is not cached to
disk.

How Flaxative itself appears in this list on other clients depends on a header the server
parses (`x-fluxer-client-properties`, and a `User-Agent` beginning `Fluxer `;
`api/utils/SessionClientIdentity.ts:48-138`). The client sends `Flaxative/<version>` and no
such header today, so it is probably listed as an unknown browser *(unverified)*. Sending
the header is one constant; whether to claim `client_platform: "desktop"` is §18 Q7.

### 8.5 Two-factor authentication

Enable: the runtime generates the secret (20 random bytes, Base32 without padding,
`app/auth/utils/AuthMfaUtils.ts:5-31`) and hands the store only the fact that one exists
and the `otpauth://totp/<issuer>:<account>?secret=…&issuer=<issuer>` text for the modal
(issuer = the instance's product name, account = the username). The modal draws the QR
code and the setup key with "Copy", and asks for the six-digit code.
`POST /users/@me/mfa/totp/enable` with `{secret, code}`, **sudo**, 10 per minute, answers
`{backup_codes: [{code, consumed}]}` (`UserAuthController.ts:66-96`,
`AuthSchemas.ts:503-539`): ten codes of the form `xxxx-xxxx`
(`api/auth/AuthUtility.ts:56-60`), shown once with "Copy". Server parameters: SHA-1, six
digits, 30 seconds, one step either side (`api/utils/TotpGenerator.ts:24-28`).

Disable: `POST /users/@me/mfa/totp/disable` with `{code}` — an authenticator or backup
code, which is also the identity proof (`UserAuthController.ts:97-123`).

Backup codes: `POST /users/@me/mfa/backup-codes` with `{regenerate: bool}`, **sudo**, 6
per minute. The emailed-challenge variant is not used (no email).

Passkeys: the list (`GET …/webauthn/credentials` → `{id, name, created_at, last_used_at}`),
"Rename" (`PATCH`, name 1–100, **sudo**) and "Delete" (`DELETE`, **sudo**; deleting the
last one also clears the passkey second factor, `api/auth/AuthMfa.ts:332-365`). Under the
list: "Add passkeys in the web app." (new string).

The QR code is drawn from the secret by the UI through `qrcode` as a canvas; it never
becomes an image file, a cache entry or a clipboard image.

### 8.6 Disable and delete

`POST /users/@me/disable`, **sudo**, 5 per hour: the server revokes every session; the
client then behaves exactly as after "Log out". `POST /users/@me/delete`, **sudo**, 5 per
hour, body empty as the web client sends it (`app/user/commands/UserCommands.ts:319-323`):
answers `{pending_deletion_at}` and revokes every session; refused while the user owns a
community (`UserOwnsGuildsError`), which the client checks first from its own guild list
to show the original's warning naming them. The modal copies the original's text; "within
14 days" is the server's `deletionGracePeriodHours` default (336) and the original
hard-codes it, so the native client does too.

### 8.7 Authorized apps

`GET /oauth2/@me/authorizations` → `{application {id, name, icon, description}, scopes,
authorized_at}`; `POST /oauth2/@me/authorizations/revoke` with `application_ids` (1–100).
No identity check (`OAuth2Controller.ts:350-416`). The page lists, shows the scopes with
the original's descriptions, and revokes one or all.

## 9. Privacy

### 9.1 The flag rules

Pure functions with one test per row of the original's handlers:

- Friend requests (`ConnectionsTab.tsx:303-318`): "Everyone" is bit 4; while it is on the
  other two switches read on and are disabled.
- Incoming calls (`CommunicationTab.tsx:96-123`): the four choices are nobody (16), friends
  only (8), custom (bits 1 and 2), everyone (4); choosing custom with neither bit set sets
  bit 1; turning both custom switches off falls back to friends only; "Receive calls
  silently" is bit 32, hidden for "nobody". The server normalises on write
  (`UserAccountSettingsService.ts:431-455`); the client shows what the answer holds.
- Group chats: the same without the silent bit.
- The server's reading, for the acceptance steps: friend requests
  (`api/utils/UserPermissionUtils.ts:20-40`), group adds (`:42-80`), calls
  (`api/channel/services/CallService.ts:95-150`), direct messages
  (`api/channel/services/DMPermissionValidator.ts:72-129`), the profile
  (`api/user/services/UserAccountLookupService.ts:136-151`).
- Two things the original's text gets wrong and the native client copies anyway, noted in
  the parity list: "silently" only applies to callers who are not friends
  (`CallService.ts:117-123`), and the bots switch does not restrict communities joined
  later (`api/guild/services/member/GuildMemberOperationsService.ts:664-685`).

### 9.2 Direct messages from community members

Turning the switch while the user is in a community opens the original's question: apply
to all current communities too, or only to those joined from now on
(`ConnectionsTab.tsx:94-191`). "All" sends `restricted_guilds` as every current guild id
(or the empty list) with the default in one patch; "Skip this step" sends the default
alone. The bots switch asks the same with its own pair.

### 9.3 Export

`POST /users/@me/harvest` (no body) or `…/harvest/filtered` (the filter of §9.4) →
`{harvest_id, status, created_at}`; `GET …/harvest/latest` → the status or `null`, polled
every 10 seconds while pending or processing and only while the page is open
(`DataExportTab.tsx:24,114-118`); `GET …/harvest/:id/download` → `{download_url,
expires_at}`, a link good for seven days (`UserContentController.ts:191-333`). 5 requests
per 30 minutes. On an instance without email the original shows the status in the page,
which is this instance's case; the page shows the status line, progress, and "Download
export", which opens the link in the browser. The link is never stored and never logged.

### 9.4 Delete my messages

`POST /users/@me/messages/bulk-delete-mine` → 202, **sudo**, 5 per 30 minutes
(`UserAccountController.ts:1295-1328`). Body (`UserRequestSchemas.ts:756-845`): `scope`
(`selected` or `inaccessible_only`), `include_dms`, `include_dms_closed`,
`include_group_dms`, `include_guilds`, `guild_filter_mode` (`exclude` or `include_only`)
with `excluded_guild_ids` or `included_guild_ids` (at most 500), `start_date` (inclusive),
`end_date` (exclusive). The wizard is the original's five steps (scope, kinds, communities,
when, confirm; `DataRequestModal.tsx:54-56,436-556`) with its two validations (one kind at
least; start before end). The result arrives later as a system DM. The confirm step is the
last thing before the request; the identity check follows it. The same wizard, without the
"inaccessible" scope and the danger copy, builds the filtered export.

### 9.5 Voice activity

`PUT /users/@me/settings/voice-activity-sharing` with `{share_voice_activity}`; the server
allows one change per 24 hours and answers `VOICE_ACTIVITY_SHARING_ON_COOLDOWN` with
`retry_after` otherwise (`UserAccountSettingsService.ts:468-585`). The switch shows the
original's confirmation, and is disabled with the time left while the user's
`last_voice_activity_sharing_change_at` is less than a day old. It decides what other
people's clients show; Flaxative has no Active now panel of its own.

## 10. Accessibility

### 10.1 Visual and keyboard

Saturation: §6.1. "Always underline links" and "Dim strikethrough text" are inputs of the
rich-text span builder. "DM message previews" adds the last message's first line under a
DM row's name (all, only when unread, or never; the original's desktop default is never).
"Show focus ring on chat text area" switches the composer's focus style. "Confirm before
starting calls" puts the original's confirmation in front of a DM call. The two voice-join
switches of row 73 act on a click on a voice channel row: require a second click, or ask.

### 10.2 Motion and animation

"Sync reduced motion setting with system" (on by default) follows the desktop's setting:
on Linux `org.gnome.desktop.interface enable-animations` through the settings portal, on
Windows `SPI_GETCLIENTAREAANIMATION`, read once at start and when the window regains
focus; where neither answers, the switch is shown off and disabled with a sentence, and
"Reduce motion" is the manual control. Reduced motion stops the client's own transitions
(the task lists them: the typing dots, the speaking ring's pulse, the unsaved-changes
flash becomes a steady colour, toasts appear without sliding) and makes GIFs, emoji and
stickers follow their switches as in the original's motion table
(`app/accessibility/state/MotionPreferencesMachine.ts:191-213`).

The four animation rows move to one place: `animate_emoji`, `gif_auto_play` and
`animate_stickers` are the account's members the client already reads in part; the task
makes every animated thing read them through one selector.

## 11. Streaming privacy

State (`fluxer_core::settings::streamer`): the six stored switches of §5.4 and
`detected: bool`. `active = enabled || (auto_enable && detected)`, and the four masks are
`active && <switch>`, as `StreamerMode.ts:82-113`.

Detection: the original polls the process list every 15 seconds for OBS and XSplit
(`fluxer_desktop/src/main/StreamerModeProcessDetection.ts:12-46,111-216`). The native
detector reuses the process list reader game detection already has (`fluxer-platform::games`),
matches the same executable names, and runs only while `auto_enable` is on. It honours
`FLUXER_GAMES_FORBID` before any read. Because it reads the process list, `auto_enable` is
**off** by default here where the original has it on (§15 D6, §18 Q4), consistent with
game detection being off by default.

What is masked, each with a test (the original's call sites are listed in the source
column of the parity list):

| Mask | Where in the native client |
|---|---|
| Personal information | the Account page is the gate ("Account and security details are hidden"); the Devices and Authorized apps pages likewise; own email wherever shown; notes (the note field of profiles, "Add note"); the tray's tooltip and menu carry no user name; the window title carries no DM partner's name |
| Invite links | an invite code in chat is drawn as the original's masked text; invite cards show the hidden state; the invite modal and the invites lists hide the code and disable "Copy" |
| Sounds | every notification and voice sound, entrance sounds and the soundboard are silent (people's voices are not sounds) |
| Notifications | no desktop notification, no badge change while active |
| Flaxative's own | the overlay is hidden; game activity sends no activity (the two specs promised this); the local status API keeps working (companion hardware must) |

Shortening user names to their first letter (`app/user/utils/NicknameUtils.ts:22-61`, used
in about 55 files of the original) is **not** built: it would touch every place a name is
drawn. Row in the parity list, §18 Q6.

A bar under the header says "Streaming privacy is on" with "Turn off" while active, as the
original's nagbar.

## 12. Advanced rows

- Developer mode: the account's `developer_mode`. On: the Developer group's two tabs appear
  in the navigation (as placeholders owned by 20), and the user-area popout gains "Copy
  build info" and "Copy voice diagnostics", the participant menu "Copy device ID" — the
  texts `--debug-info` already produces. Off: the two tabs are not listed. Copy ID items
  stay unconditional, as the original (`app/channel/components/MessageActionMenu.tsx:429-436`).
- "Hide messages from blocked users": the selector that collapses blocked messages into
  one row drops them instead, except a message that is the target of a jump
  (`MessageGroupingUtils.ts:171`).
- "Send file messages in order": messages with attachments in one channel are sent one
  after another in the order they were submitted, each waiting for the previous to be
  accepted (`MessageCommands.tsx:707-736`).
- "Keyboard hints": tooltips that carry a shortcut show or hide it.

The native Advanced tab keeps its present layout (sections) and gains these rows in the
sections they belong to; the original's search-driven list is not copied (§15 D7).

## 13. Privacy rules and testing

### 13.1 Never in a log

No `tracing` call at any level, `Debug` output, panic message, `--debug-info` line,
`--record` file, test artefact or golden carries: a password or its length; a TOTP secret,
an `otpauth` text, a code, a backup code; a recovery key; a sudo token; the new session
token; a session `id_hash`, `masked_ip`, location or client description; an export link; a
passkey's name or id; an authorized application's name; the filter of a deletion request.
The types that hold them implement `Debug` by hand as their name only, and the secrets are
`secrecy::SecretString`, as the identity check's answer already is. Fixtures use made-up
values that are visibly so (`EXAMPLE-RECOVERY-KEY`, `198.51.100.x`). Reviewers grep every
diff for `tracing::`, `{:?}` and `dbg!` near those types.

Never on disk: the TOTP secret, backup codes, the recovery key, the session list, the
export link. On disk: the new token, in the keyring only, where the old one was.

Clipboard: "Copy" of a recovery key, backup codes or the setup key is a user action and
puts text on the clipboard; nothing is copied without a press.

### 13.2 Tests

- `fluxer-proto`: every fixture round-trips; the schema-coverage test of §5.1; the
  byte-preservation property of §5.2 on a recorded snapshot with members this client does
  not know.
- `fluxer-core`: reducer tests for every rule of §5.3, §6.3, §7.4, §8, §9, §10, §11, §12;
  a redaction test that formats every secret-holding type with `{:?}` and asserts the
  secret's bytes are absent.
- `fluxer-ui`: goldens of every new page and modal in Dark; a light-theme golden of each
  of the screens of acceptance item 2; the source guard of §6.2; simulator tests that the
  pages emit the actions of the rules.
- `fluxer-platform`: the capture-app detector over fixture process lists only; the forbid
  switch honoured before any read.
- `apps/fluxer`: the acceptance test (the plan's last task) in-process against the
  devserver, with the log captured and searched for every secret the run used.
- What only Charles can check goes to `docs/acceptance/settings.md`: the real server's
  refusals and wording, the web client following a theme change, the system scheme switch
  on his desktop, a real authenticator app scanning the code, zoom on his monitors, the
  light theme by eye, the session list as another client shows it.

### 13.3 What agents never do

As every plan since the overlay: no agent and no CI job opens a window, dialog,
notification or portal on Charles's desktop, reads his processes, devices, microphone or
camera, or contacts the live instance. `cargo xtask ci` sets `FLUXER_CAMERA_FORBID`,
`FLUXER_OVERLAY_FORBID`, `FLUXER_GAMES_FORBID`, `FLUXER_KWIN_FORBID` and
`FLUXER_NO_DESKTOP_NOTIFICATIONS`; the streamer detector and the system-scheme and
reduced-motion readers take their source as an argument and tests pass fixtures or fakes.
A test that needs a real display (the system scheme changing, the scale factor applied to
a window) is opt-in and runs only inside `tools/overlay-private-display.sh`.

## 14. Parity plan

- A new list `docs/parity/usersettings.md` with every row of §3.2, numbered as there, in
  the status-table format, with the screenshot test that shows each built row and, for the
  simplified ones, what differs.
- `docs/parity/settings.toml`: the 68 entries `planned`, owner 7, each become `done` (with
  a note where partial) or keep `planned` with the owner of §4.2 (13–20). The three chat
  entries owned by 4 whose note says "planned for sub-project 7" go to 20. Entries of §4.3
  become `dropped` with the reason, except the billing ones, which stay `planned`, owner
  20, with the note "hidden unless the instance enables premium".
- `xtask parity-check`: owners up to 20; `usersettings.md` among the checked lists; 7
  joins the sub-projects "that have built their UI", so no `later (7)` may remain: every
  such row of §3.1 is re-pointed to its new owner in the same task, keeping its issue.
- `fluxer-core/src/settings_tabs.rs` and the `settings_nav` test follow: section owners,
  the billing group's visibility rule, the Developer tabs' rule.
- The program overview gains rows 13–20 and row 7 is renamed "User settings" with what was
  built.
- Placeholders never again name a sub-project number the user cannot look up: the text
  becomes "Not available in Flaxative yet." (new string).

## 15. Deviations from the original (deliberate)

- **D1.** Devices, Authorized apps and Blocked users stay in the navigation as well as
  behind "Manage".
- **D2.** "Require a passkey as your second factor" is not offered (lock-out from this
  client).
- **D3.** No HDR section.
- **D4.** No "Use Fluxer Sans on Windows": the client always draws its bundled fonts.
- **D5.** "Auto" time and date mean the `en-US` forms.
- **D6.** "Turn on automatically when OBS or XSplit is detected" is off by default.
- **D7.** The Advanced tab is sections, not the original's searchable list.
- **D8.** Custom themes are absent, with a sentence saying so, until sub-project 18.
  *Amended 2026-12-24: sub-project 18 is approved with the CSS engine of §4.2, and the Themes
  page imports a CSS file (§6.3); the sentence stays only where a theme cannot be kept.*
- **D9.** The selection mode of Devices and Authorized apps (Shift+X) is check boxes.
- **D10.** The password field accepts up to 256 characters (the server's limit), not 128.
- **D11.** User names are not shortened by streaming privacy.

## 16. Risks and what could not be verified

- **No request was made to any server and nothing was run.** Every protocol fact is from
  reading the upstream sync at 45cc79a94, partly through read-only search agents whose
  reports were spot-checked (routes of §8.2, §8.4, §8.6, §9.3–9.5 and the theme enum were
  re-read) but not re-read line by line. Line numbers are approximate.
- **The upstream sync is not the fork the instance runs.** The earlier specs read
  `~/src/fluxer-soundboard` at ba98441b4; whether the instance's server has every route
  named here (in particular `POST /users/@me/password`, the recovery kit, `dark_legacy`
  and `system` in the theme enum, `/harvest/filtered`, `bulk-delete-mine`) was not
  checked. The first protocol task compares against the vendored OpenAPI document in the
  repo and reports each route that is missing there; a missing route turns its control
  into the server's refusal shown as text, not a crash.
- **`features.account_identity`** is not in the recorded discovery document; that the
  instance uses username sign-in is taken from the Profile spec. On an email-identity
  instance without email, neither password route would work and the row would show its
  sentence only.
- **The synced-preferences field numbers** of five members (§5.2) and of the `privacy`
  block were not collected.
- **iced at the pinned version**: whether the theme function can return a non-`'static`
  token set cheaply per frame, whether the system scheme is reported live, whether a scale
  factor change applies to an open window. Each is read by the task that needs it, which
  stops and asks if the answer is no.
- **The light theme's contrast** in views that were only ever looked at in dark (embeds
  with author colours, role colours on a light background, the speaking ring, selection
  colours) is unknown until the goldens exist; the original solves role-colour contrast
  with its own rule, which the sweep task finds and copies.
- **How Flaxative appears in the Devices list of other clients** (§8.4), and whether any
  account on the instance is unclaimed.
- **What the native client does today** for the rows marked *(unverified)* in §3.2 (a
  per-community DM switch, DM row previews, where the emoji-animation switch sits) was
  inferred from greps, not read.
- **The gateway after a password change**: that the server closes the old session's
  connection and that a re-identify with the new token resumes cleanly was read from
  `api/auth/AuthSession.ts:199-226`, not exercised.
- **Dense layout metrics** were not collected.
- **Rate limits** were read, not exercised; the write queue's 500 ms spacing is this
  document's choice, not the original's.

## 17. Issues

Existing issues this sub-project closes or advances: #1101 (the Account tab; closed by the
acceptance task). Referenced and left open, re-owned by §14: #142, #182, #928, #937, #938,
#993, #994, #1092, #1094, #1095. New `follow-up` issues are created by the parity task for
each row of §3.2 marked "later" that has none, one per follow-up sub-project of §4.2.

## 18. Open questions for the owner (the recommended answer is what gets built)

- **Q1 — The scope.** Recommended: §4.1 as ranked, 24 tasks. Alternative: stop after rank
  3 (themes, message display, account: about 16 tasks) and take privacy, accessibility and
  streaming privacy as a second round. This is the one question worth answering before the
  build starts.
- **Q2 — Custom themes.** Recommended: not in this sub-project; sub-project 18 with theme
  files that are the `:root` colour-variable subset of CSS, so a file works in both
  clients and the web editor's changes can be read. Alternatives: a TOML format of
  Flaxative's own (simpler to parse, works nowhere else); or pull a minimal "load one theme
  file" into this sub-project (two more tasks).
  *Answered 2026-12-23 by Lara: neither the subset nor TOML. Real theme CSS, through the
  bounded engine described in §4.2's amendment.*
- **Q3 — Which themes.** Recommended: all five of the original. Alternative: Dark, Light
  and System only (Coal and Dark (legacy) cost one generator block each and no UI work).
- **Q4 — Streaming privacy's automatic detection.** Recommended: built, off by default,
  since it reads the process list. Alternative: on by default as the original; or not
  built at all (manual switch only), saving most of one task.
- **Q5 — The QR code.** Recommended: add the `qrcode` crate. Alternative: no new
  dependency, the setup key and a "Copy setup link" only — workable, but typing 32
  characters into a phone is what the QR code exists to avoid.
- **Q6 — Shortened user names under streaming privacy.** Recommended: not built (D11).
  Alternative: built in the member list, chat and the user area only.
- **Q7 — What Flaxative calls itself to the server.** Recommended: keep
  `Flaxative/<version>` and add `x-fluxer-client-properties` with `client_platform:
  "desktop"` and the OS, so the Devices list of every client shows a sensible row.
  Alternative: change nothing and accept "unknown" there.
- **Q8 — The billing tabs.** Recommended: hidden by the original's rule (§4.3).
  Alternative: removed from the native client altogether.
- **Q9 — Sensitive content.** Recommended: later, with the gate, in 20. Alternative: the
  three choices now, written to the account for the benefit of the other clients, with a
  sentence that Flaxative itself does not blur yet.
- **Q10 — Numbering.** Recommended: 13–20 as in §4.2. Alternative: the owner's own
  numbers; only the parity task depends on them.

## 19. Sources

The original at `~/src/fluxer-upstream-sync`, 45cc79a94: the files named in §3.2, §4.3 and
§5–§12; in particular `SU/SettingsConstants.tsx`, `SU/SettingsVisibility.ts`,
`SU/SettingsNavigationGroups.ts`, `app/accessibility/state/Accessibility.ts`,
`app/theme/state/{Theme,AccountTheme}.ts`, `app/streamer_mode/state/StreamerMode.ts`,
`sch/domains/user/UserRequestSchemas.ts`, `sch/domains/auth/AuthSchemas.ts`,
`api/user/controllers/{UserAccountController,UserAuthController,UserContentController}.ts`,
`api/auth/AuthController.ts`, `api/auth/services/{SudoVerificationService,SudoModeService}.ts`,
`api/user/services/UserAccountSettingsService.ts`, `api/instance/InstanceController.ts`,
`api/stripe/BillingConfigCache.ts`, `fluxer_app/scripts/GenerateColorSystem.ts`.

The native client at d9c359caa: `crates/fluxer-core/src/{settings_tabs.rs,admin/sudo.rs,persist.rs,shell/settings.rs}`,
`crates/fluxer-proto/src/{models/settings.rs,models/instance.rs,prefs/mod.rs}`,
`crates/fluxer-ui/src/{theme/,screens/settings/}`, `crates/fluxer-api/src/{settings.rs,auth.rs,client.rs}`,
`xtask/src/{gen_theme.rs,parity_check.rs,main.rs}`, `fixtures/rest/well_known.json`,
`docs/parity/`.

Earlier documents: the program overview; the Profile, Game activity, Overlay, Desktop
shell, Camera, Screen share and Text chat designs; the Profile and Game activity plans.
