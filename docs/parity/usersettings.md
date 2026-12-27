# User settings parity

Where the native client stands on the original's user settings at the end of User settings
(sub-project 7, `docs/superpowers/plans/2026-11-22-settings.md`): every row of the Settings
spec's inventory (§3.2 "The original's user settings, tab by tab", numbered as there, in the
Area column), the deliberate deviations (§15), what was deferred to sub-project 7 by earlier
sub-projects (§3.1) and where it went, every new string, and the follow-ups.

Status is one of:

- `done`: built; the last column names the native module and the screenshot test that shows
  it, and after "Partial:" what of the original is still missing, with its issue, or after
  "Simplified:" how it differs.
- `later (N)`: built by follow-up sub-project N of Settings spec §4.2 (13 pop-out windows, 14
  multiple accounts, 15 voice messages, 16 read aloud, 17 interface language and spellcheck, 18
  theme files and sharing, 19 keyboard, 20 the parity remainder), each with one `follow-up`
  issue listing its rows (#1236 to #1243); `later (2)` is the voice sub-project's own gap list
  (#142).
- `not planned`: not applicable on this instance or in this client (Settings spec §4.3); the
  last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks this list as it checks the
others: every row has a status, a `later` names its sub-project, a `not planned` gives a
reason, and no row of any list is `later (7)` now that User settings has built its UI.

Fork paths as in the spec (`app/` = `fluxer_app/src/features/`, `T/` =
`app/user/components/modals/tabs/`, `SU/` = `app/user/components/settings_utils/`), at the
upstream sync 45cc79a94. Native paths: `ui/` = `crates/flaxative-ui/src/screens/settings/`,
`core/` = `crates/flaxative-core/src/settings/`. "Settings N" is the plan's Task N. Screenshots
are the golden images of `crates/flaxative-ui/tests/screenshots.rs` (`fixtures/golden/`), with a
reference copy in `docs/screenshots/`; every person, address and code in them is made up.

The owner's decisions, as built: "Auto" time format is the `en-US` form, 12-hour everywhere
(D5); "System" on a desktop whose colour scheme is unknown shows Dark
(`core/appearance.rs` `effective`); "Turn on automatically when OBS or XSplit is detected" is
built and off by default (D6); adding a passkey, custom themes (begun since, row 4), pop-out
windows, multiple accounts, voice message recording, read aloud, the interface language and
everything billing are out of this sub-project (Settings spec §4.2, §4.3); the recovery kit is never offered as a
download or for printing (§13.1); streaming privacy does not shorten user names (D11).

## Themes and Appearance

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Themes (1) | Base theme: Dark, Dark (legacy), Coal, Light, System (swatches; arrow keys cycle) (`app/theme_settings/components/ThemeSelector.tsx:82-133`) | done | `ui/themes.rs` (Settings 12) over the four token sets of `xtask gen-theme` (Settings 7), chosen at run time (Settings 8, 9); the switch, slider and progress bar are the original's in every theme (#1207); "System" follows the desktop's colour scheme (`flaxative-platform::appearance`, #1234) and shows Dark when the desktop says nothing. Screenshots `settings_themes`, `settings_themes_light`, `theme_swatch_dark`, `theme_swatch_dark_legacy`, `theme_swatch_coal`, `theme_swatch_light`, and the `light_*` goldens. The original's per-component `.theme-light` rules are applied where this client draws the component (`theme::palette`, #1209; inventory in its PR). Partial: the swatch group has no focus ring; left of #1209: the popout and tooltip shadows (no shadow drawn in any theme), `--message-preview-card-*` and the secondary button's `--form-surface-background` (not followed in the dark themes either), the GIF favourites' text shadow and hover backdrop, the spectators popout's shadows |
| Themes (2) | "Sync theme across devices" (`BaseThemeSection.tsx:54-61`) | done | `ui/themes.rs`; off keeps this device's theme in the local `[appearance]` table (Settings 5, 12). Screenshot `settings_themes` |
| Themes (3) | "This account": "Use the desktop app theme for this account", "Theme to edit" (`ThisAccountSection.tsx:87-106`) | done | deviation (multi-instance plan decision 11, Task 23): with several accounts the window follows the first account in rail order; "This account" shows "Sync theme across devices" for it, and for any other account the switch on and disabled with "The window follows {label}."; no "Theme to edit". With one account the section is not shown, as before. Screenshots `settings_themes_this_account_first`, `settings_themes_this_account_other`; `docs/parity/multi-instance.md` |
| Themes (4) | "Your themes": import CSS, import folder, enable, reorder, link, export, delete (`YourThemesSection.tsx`) | later (18) | begun, experimental (sub-project 18, Settings spec §4.2, §6.3): one theme on this device, imported from a CSS file, turned on and off or removed (`ui/custom_theme.rs`, `user_theme.rs`; engine `flaxative-core::theme_css`). The client matches the theme's selectors against a list of the original's parts and draws the ones it can in its own widgets; the page counts what is drawn, approximated and not supported. Pictures and fonts come from files the user chooses; a picture the theme links to can also be downloaded, once for each press of "Download". A video plays behind the client without sound. `--no-custom-theme`, or a last start that did not finish, starts without it, and the tray turns it off. The theme's own options (`@property` rules and switches) are controls on the page; the community list can lie across the top or the bottom. `backdrop-filter: blur()` is drawn behind popups, with a GPU; `@keyframes` and transitions ease colours and sizes, not positions. Not there: several themes, folders, reorder, link, export, sharing (#1241), WOFF2 fonts, `transform` in animations. Not compared with the original by eye yet |
| Themes (5) | "Colors and fonts": every variable, with reset (`ColorsAndFontsSection.tsx`) | later (18) | theme files and sharing (#1241) |
| Themes (6) | "Assets", "Desktop window", "Share and back up", "Quick CSS", "Trusted sites" | later (18) | theme files and sharing (#1241) |
| Appearance (7) | Theme: the sentence with the link to "Themes" (`T/appearance_tab/ThemesLinkContent.tsx:9-25`) | done | `ui/appearance.rs` (Settings 12). Screenshot `settings-appearance` |
| Appearance (8) | High dynamic range (`AppearanceTabHdrTab.tsx:41-62`) | not planned | the client draws images in SDR; the section is not shown (D3) |
| Appearance (9) | App zoom level: 50–200 %, step 1, reset; the zoom keys (`ScalingTab.tsx:124-155`) | done | `ui/appearance.rs`, the window's scale factor and Ctrl+= / Ctrl+- / Ctrl+0 (Settings 11, 12); the window size is saved in unzoomed units (#1214, #1222). Screenshot `settings-appearance`. On Windows (#1230) and X11 (#1253) the displays' work areas are given in each monitor's logical pixels, the saved position's unit |
| Appearance (10) | Messages: "Comfy" / "Dense" (`MessagesTab.tsx:232-287`) | done | `ui/appearance.rs` and the dense message row (Settings 11, 12). Screenshots `settings_appearance_dense`, `chat_dense`. Partial: Dense's 2 rem hanging indent, the inline "(edited)", the "Community" tag, the Dense system message and the compact reply spine offsets are not drawn |
| Appearance (11) | "Chat font size": 12–24 px; reset (`ScalingTab.tsx:42-104`) | done | Settings 11, 12. Screenshots `chat_font_12`, `chat_font_24`. Partial: the line height keeps 22/16 of the size |
| Appearance (12) | "Space between message groups": 0, 4, 8, 16, 24 px, per mode (`MessagesTab.tsx:252-278`) | done | Settings 11, 12. Screenshots `chat_spacing_0`, `chat_spacing_24` |
| Appearance (13) | "Hide user avatars" (Dense only) (`MessagesTab.tsx:288-300`) | done | Settings 11, 12. Screenshot `chat_dense_avatars` |
| Appearance (14) | The live message preview (`T/AppearanceTab.tsx:113`) | done | the message widget, inert, with the original's five messages at a fixed sample time (Settings 12). Screenshot `settings-appearance` |
| Appearance (15) | Interface: channel list typing indicators (`InterfaceTab.tsx:124-161`) | later (20) | the indicator itself is not built; the section is a placeholder; the parity remainder (#1243) |
| Appearance (16) | "Show unread indicator on muted channels" (`ChannelListTab.tsx:15-25`) | done | `ui/appearance.rs` (Settings 12), the synced `show_faded_unread_on_muted_channels`. Screenshots `settings-appearance`, `sidebar_muted_channels` |
| Appearance (17) | Active now: "Show active now on the home screen" (`ActiveNowTab.tsx:10-28`) | later (20) | with the Active now panel, which is not built; the parity remainder (#1243) |
| Appearance (18) | Streaming privacy: the switch, "Turn on automatically when OBS or XSplit is detected", four masks (`StreamerModeTab.tsx:48-89`, `app/streamer_mode/state/StreamerMode.ts:14-113`) | done | `core/streamer.rs`, `flaxative-platform::streamer` (Settings 21), `ui/streamer.rs` and the masks (Settings 22): the bar, the account pages' gate, invite links, notes, sounds, notifications, the overlay, game activity, the tray and the window title. The automatic switch is off by default and says that it reads program names (D6). Profile connections (popout and modal), the DM-only search filters (`in:`, `-in:`) and invite links in the DM list's preview are masked too (#1244; the inbox draws its entries as message rows, masked since Settings 22; this client has no Connections settings page). The thread-creation pane's quote of its source message masks its invite links too (#1267). Screenshots `settings_streaming_privacy`, `streamer_bar`, `chat_invite_masked`, `invite_modal_masked`, `profile_note_hidden`, `profile_popout_connections_hidden`, `search_filters_masked`, `dm_preview_invite_masked`, `inbox_invite_masked`. Partial: user names are not shortened (D11) |

## Language

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Language (19) | "Interface language": 44 locales (`T/LanguageTab.tsx:549`) | later (17) | English only, no string catalogue; the section is a placeholder; interface language and spellcheck (#1240) |
| Language (20) | "Regional format" (`LanguageTab.tsx:460-584`) | later (17) | with row 19 (#1240) |
| Language (21) | "Time format": Auto / 12-hour / 24-hour (`LanguageTab.tsx:596-599`) | done | `ui/language.rs` (Settings 12), every time through `flaxative_core::time::format` (Settings 10, 11); Auto is 12-hour (D5). Screenshots `settings_language`, `chat_24_hour`. The profile's local time too (#1213) |
| Language (22) | "Date format": Auto / ISO 8601 / Day first / Month first (`LanguageTab.tsx:610-613`) | done | `ui/language.rs`. Screenshots `settings_language`, `chat_day_first`. Partial: the members page's "joined" dates stay 24-hour, as the original's `MemberTableRow.tsx` |
| Language (23) | Spellcheck (`LanguageTab.tsx:625-846`) | later (17) | the section is a placeholder; interface language and spellcheck (#1240) |

## Account, with Devices and Authorized apps

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Account (24) | The tab replaced by a gate while streaming privacy hides personal information (`T/AccountSecurityTab.tsx:27-35`) | done | `Panel::StreamerGate` for Account, Devices and Authorized apps, their modals included (Settings 22), and for Accounts, which lists every account's username and instance (#1393). Screenshot `settings_account_gated` |
| Account (25) | "Email address" masked, "Reveal"; "Change email" (`AccountTab.tsx:79-123`) | done | `ui/account.rs` (Settings 15). Simplified: the masked address with "Reveal" where the account has one; no change flow, this instance sends no email (§4.3). Screenshot `settings_account_email_identity` |
| Account (26) | "Password", "Last changed: …", "Change password" (`AccountTab.tsx:212-240`, `PasswordChangeModal.tsx`) | done | `core/account.rs` (Settings 13), the token swap of `apps/flaxative/src/account_rt.rs` (Settings 14), `ui/password_modal.rs` (Settings 15): `POST /users/@me/password` on a username instance; on an email instance the row says "Change your password in the web app." (§8.2). Screenshots `settings_account`, `password_modal`, `password_modal_mismatch` |
| Account (27) | "Recovery kit": create, create a new one (confirm), the key shown once; the reminder (`RecoveryKitSettings.tsx:199-306`) | done | `ui/account.rs`, `ui/recovery_kit_modal.rs` (Settings 15). Screenshots `settings_account_no_kit`, `recovery_kit_modal`. The modal says "Your old recovery kit no longer works." when the new kit replaced one (#1232). Deliberately not offered: "Download PDF", "Print" and "Include my two-factor backup codes": the kit never becomes a file (§13.1) Added: a copied key or codes are cleared from the clipboard after 60 seconds if it still holds them, said beside "Copy" (#1469). |
| Account (28) | Single sign-on "Connect" / "Disconnect" (`SsoConnectRow.tsx`) | not planned | `sso.enabled: false` on this instance (§4.3) |
| Account (29) | Unclaimed account: "Add email", "Set password" (`AccountTab.tsx:127-176`) | later (20) | nobody on the instance is unclaimed *(unverified)*; the parity remainder (#1243) |
| Account (30) | "Authenticator app": "Set up" (QR code, setup key, code) / "Turn off" (`SecurityTab.tsx:339-374`) | done | `core/security.rs` (Settings 13), `ui/security.rs`, `ui/totp_modal.rs` with the `qrcode` crate (Settings 16). Screenshots `settings_security_off`, `settings_security_on`, `totp_modal` |
| Account (31) | "Backup codes": "View codes", "Copy", "Regenerate" (`SecurityTab.tsx:376-400`) | done | `ui/backup_codes_modal.rs` (Settings 16). Screenshot `backup_codes_modal`. Shown with any second factor, the authenticator app or passkeys (#1231). Partial: no intro step before the identity check Added: a copied key or codes are cleared from the clipboard after 60 seconds if it still holds them, said beside "Copy" (#1469). |
| Account (32) | Passkeys: list, "Rename", "Delete" (`SecurityTab.tsx:424-467`) | done | `ui/security.rs` (Settings 16). Screenshots `settings_security_on`, `passkey_delete_last`; the last passkey's delete warns as the original when passkeys are a second factor (#1231) |
| Account (33) | "Add passkey" (`SecurityTab.tsx:402-423`) | later (20) | a platform authenticator and an origin in the server's `auth.passkeys` allow-list; the row says "Add passkeys in the web app."; the parity remainder (#1243) |
| Account (34) | "Require a passkey as your second factor" (`SecurityTab.tsx:471-482`) | later (20) | a passkey account now signs in through the browser ("Sign in with your browser", #1534), so turning it on here no longer locks the user out of this client; the toggle itself is still to build, the parity remainder (D2) |
| Account (35) | "Authorized apps" → "Manage": list, "View permissions", "Revoke access", revoke all (`T/AuthorizedAppsTab.tsx:79-495`) | done | `ui/authorized_apps.rs` (Settings 16), also in the navigation (D1). Screenshots `settings_authorized_apps`, `authorized_app_permissions`. Partial: app icons are the placeholder icon; no "Clear selection" |
| Account (36) | "Devices" → "Manage": current device, other devices, "Device details", revoke one or several, "Sign out all other devices" (`T/DevicesTab.tsx:104-470`) | done | `ui/devices.rs` (Settings 16), also in the navigation (D1). Screenshots `settings_devices`, `device_details`, `settings_devices_selected`. Simplified: check boxes for the Shift+X selection mode (D9) |
| Account (37) | "Disable account" (`DangerZoneTab.tsx:246-261`) | done | `ui/danger_modals.rs` (Settings 15): nothing is sent before the confirmation, then the identity check. Screenshot `disable_account_modal` |
| Account (38) | "Delete account", the owned-communities warning, "within 14 days" (`AccountDeleteModal.tsx:21-89`) | done | `ui/danger_modals.rs` (Settings 15). Screenshots `delete_account_modal`, `delete_account_owner_warning` |
| Account (39) | "Blocked users" (`T/BlockedUsersTab.tsx`) | done | existed before (Daily use 33), `ui/blocked_users.rs`. Screenshot `blocked_users` |

## Privacy

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Privacy (40) | "Who can see your full profile" (`ProfilePrivacyTab.tsx:78`) | done | `ui/privacy.rs` (Settings 18). Screenshot `settings_privacy` |
| Privacy (41) | Friend requests: "Everyone", "Friends of friends", "Community members" (`ConnectionsTab.tsx:303-318`) | done | `ui/privacy.rs`, the skeleton's "connections" section, "Friends & direct messages" (#1233, Settings 23). Screenshot `settings_privacy` |
| Privacy (42) | "Review who can message you" alert and the privacy setup modal (`ConnectionsTab.tsx:192-222`) | later (20) | the page itself is the review; the parity remainder (#1243) |
| Privacy (43) | "Allow direct messages from community members", "apply to all communities / new only" (`ConnectionsTab.tsx:94-191,242-265,340`) | done | `core/privacy.rs` (Settings 17), `ui/privacy.rs` (Settings 18). Screenshots `settings_privacy`, `dm_apply_to_all_modal`. Partial: the communities are listed without their icons |
| Privacy (44) | "Allow direct messages from community bots" (`ConnectionsTab.tsx:266-294,349`) | done | as row 43. Screenshot `settings_privacy` |
| Privacy (45) | Incoming calls: "Allowed callers", the custom switches, "Receive calls silently" (`CommunicationTab.tsx:96-217`) | done | the original's flag arithmetic (`core/privacy.rs`), the page (Settings 18). Screenshots `settings_privacy`, `settings_privacy_calls_custom` |
| Privacy (46) | Group chats: "Allowed invites" and the custom switches (`CommunicationTab.tsx:233-256`) | done | as row 45. Screenshot `settings_privacy` |
| Privacy (47) | "Share your voice activity with friends", once per 24 hours, confirm (`ActiveNowTab.tsx:111-151`) | done | Settings 17, 18. Screenshots `settings_privacy`, `voice_activity_confirm`. The card's border is `--border-color` in every theme (#1208) |
| Privacy (48) | Game activity (a Flaxative addition) | done | existed before (sub-project 12), `ui/game_activity.rs`, in its place. Screenshots `settings_game_activity_off`, `settings_game_activity_on` |
| Privacy (49) | Sensitive content: three choices, the iOS switch, the age range row (`SensitiveContentTab.tsx:209-328`) | later (20) | with the mature-content gate: a switch that does nothing here would mislead; the section is not shown; the parity remainder (#1243) |
| Privacy (50) | "Export my data": the wizard, the status line, "Download export" (`DataExportTab.tsx:88-171`, `DataRequestModal.tsx`) | done | `core/data_requests.rs` (Settings 17), `ui/privacy.rs`, `ui/data_request.rs` (Settings 18). Screenshots `settings_privacy_export_processing`, `settings_privacy_export_ready`, `data_request_scope`, `data_request_kinds`, `data_request_communities`, `data_request_when` |
| Privacy (51) | "Delete my messages": the same wizard (`DataDeletionTab.tsx:37`) | done | as row 50: nothing is sent before the last confirmation, then the identity check. Screenshot `data_request_confirm_delete`. Simplified: dates are text fields (`YYYY-MM-DD HH:MM`); the client has no date picker |

## Accessibility

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Accessibility (52) | "Saturation" 0–100 (`VisualTab.tsx:101-110`) | done | `ui/accessibility.rs` (Settings 19), the factor applied to the tokens (Settings 7). Screenshots `settings_accessibility`, `chat_saturation_0` |
| Accessibility (53) | "Always underline links" (`VisualTab.tsx:124`) | done | Settings 19. Screenshot `chat_links_underlined` |
| Accessibility (54) | "Dim strikethrough text" (`VisualTab.tsx:130`) | done | Settings 19. Screenshot `chat_strikethrough_not_dimmed` |
| Accessibility (55) | "DM message previews": all / unread only / none (`VisualTab.tsx:141`) | done | Settings 19. Screenshots `dm_list_previews`, `dm_list_previews_unread_only`. The newest message loaded this session, its Markdown drawn inline on one line, as the original's desktop row (#1229); invite links in it masked while streaming (#1244). No relative time, as the desktop original (its mobile layout only). The other DMs get theirs from `POST /users/@me/preload-messages` while previews are shown (the 1000 newest, 100 per request, one at a time) and from the 220 ms hover preload of every channel row (`useChannelHoverPreload.ts`) (#1259). Deviation to confirm: the original calls `preload-messages` only in its mobile layout, with at most 100 DMs (`DirectMessageList.tsx`); its desktop has its boot-state snapshot (`BootStateHydration.ts`) instead, which this client lacks. Guild icons, favourites and sidebar thread rows are not hover-preloaded yet (#1323) |
| Accessibility (56) | "Announce new messages" (`T/AccessibilityTab.tsx:225`) | later (19) | no accessibility tree; the section is not shown; keyboard (#1242) |
| Accessibility (57) | Text to speech: speed, "Natural voice", "Narrator voice", "Play sample" (`NaturalVoiceSettings.tsx`) | done | read aloud (#1239): Kokoro-82M q8 (2 threads, first chunk ≤ 70 characters), eSpeak NG / WinRT as the system voice; screenshots `settings_accessibility_tts`, `settings_accessibility_tts_downloading`, `settings_accessibility_tts_other_language` |
| Accessibility (58) | "Show focus ring on chat text area" (`KeyboardTab.tsx:29`) | done | Settings 19, `widgets::focus_ring`. Screenshot `settings_accessibility` |
| Accessibility (59) | "Escape key exits keyboard mode", "Show context menu keybinds" (`KeyboardTab.tsx:35-41`) | later (19) | no message keyboard mode; keyboard (#1242, #937) |
| Accessibility (60) | "Confirm before starting calls" (`KeyboardTab.tsx:47`) | done | Settings 19. Screenshots `settings_accessibility`, `call_confirm_modal` |
| Accessibility (61) | "Join P2P calls without asking" (`KeyboardTab.tsx:53`) | not planned | the client has no P2P calls |
| Accessibility (62) | "Play animated emojis" (`AnimationTab.tsx:169`) | done | Settings 19: the switch here, one source for every animated emoji. Screenshot `settings_accessibility` |
| Accessibility (63) | "Automatically play GIFs when Fluxer is focused" (`AnimationTab.tsx:176`) | done | Settings 19. Screenshot `settings_accessibility`. Core's GIFV players follow the same rule (#1228) |
| Accessibility (64) | "Play GIFs in the GIF picker" (`AnimationTab.tsx:187`) | done | Settings 19. Screenshot `settings_accessibility` |
| Accessibility (65) | "Sticker animations": always / on interaction / never (`AnimationTab.tsx:221`) | done | Settings 19. Screenshot `settings_accessibility` |
| Accessibility (66) | "Sync reduced motion setting with system", "Reduce motion" (`MotionTab.tsx:50-57`) | done | Settings 19; the desktop's setting read by `flaxative-platform::appearance` (#1234); where the desktop reports nothing, the sync switch is off and disabled with a sentence. Screenshot `settings_accessibility`. Partial: a change of the desktop's setting shows at the window's next focus |
| Accessibility (67) | "Stay fully interactive when unfocused" (`MotionTab.tsx:65`) | done | Settings 19. Screenshot `settings_accessibility`. GIFV playback too (#1228) |
| Accessibility (68) | "Enable text selection" (`AdvancedAccessibilityControls.tsx:65-77`) | not planned | text is always selectable here (Text selection spec) |
| Accessibility (69) | "Enable video seek thumbnails", "Smooth scrolling", "Use autoscrolling" (`AdvancedAccessibilityControls.tsx:92-157`) | later (20) | the parity remainder (#1243) |

## Advanced, Chat, Notifications, Shortcuts, Desktop

The rows that were not `done` in `docs/parity/settings.toml` when the sub-project started.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Advanced (70) | "Developer mode" (`AdvancedClientDeveloperControls.tsx:7-19`) | done | `ui/advanced.rs` (Settings 20): the switch, the Developer tabs listed with it (`SettingsTab::listed`), "Copy build info" in the status popout, "Copy device ID" in the participant menu. "Copy voice diagnostics" in the status popout, which copies what `--debug-info` prints (#1226; the original copies its stats JSON, which this client does not have). Screenshots `settings_advanced_developer`, `settings_nav_developer_mode`, `status_popout_developer`. The "Debug …" rows of the menus and their dialogs (`flaxative-core/src/record_debug.rs`, `screens/main/modals/record_debug.rs`, #1243: the record as indented JSON). Partial: the mature-content resets beside them wait for the mature-content gate (20, #1243) |
| Advanced (71) | "Hide messages from blocked users" (`MessageGroupingUtils.ts:171`) | done | `ui/advanced_chat.rs`, `selectors::message_list` (Settings 20). Screenshot `settings_advanced_chat` |
| Advanced (72) | "Send file messages in order" (`MessageCommands.tsx:707-736`) | done | Settings 20, `chat::uploads`. Screenshot `settings_advanced_chat` |
| Advanced (73) | "Voice channel join behavior": double-click; confirm (`AdvancedAppearanceControls.tsx:82-101`) | done | Settings 20. Screenshots `settings_advanced_developer`, `voice_join_confirm` |
| Advanced (74) | "Keyboard hints" (`AdvancedAppearanceControls.tsx:69-80`) | done | Settings 20: the settings button, pins and inbox tooltips show their keys. Screenshot `settings_advanced_developer`. Partial: key caps use one colour pair in every theme (the original's light override is a fixed colour) |
| Advanced (75) | "Enable favorites" and the Favorites space (`app/messaging/state/Favorites.ts`) | later (20) | the parity remainder (#1243) |
| Advanced (76) | "Show Neko", "Keep Neko still" (`AdvancedAppearanceControls.tsx:43-67`) | later (20) | the parity remainder (#1243) |
| Advanced (77) | "Show help center button", "Show download button", "Show Plutonium button" (`AdvancedAppearanceControls.tsx:116-153`) | not planned | the client has none of the three buttons |
| Advanced (78) | "Use Fluxer Sans on Windows" (`AdvancedAppearanceControls.tsx:30-41`) | not planned | the client always draws its bundled Fluxer Sans (D4) |
| Advanced (79) | "Unread badge customization" (`AdvancedExperimentalControls.tsx:13-24`) | later (20) | the parity remainder (#1243) |
| Advanced (80) | "Emoji and sticker cloning shortcuts" (`CloneExpressionMenuItem.tsx:31-45`) | later (20) | the parity remainder (#1243) |
| Chat (81) | Search engines, translators, reverse image search (`T/chat_settings_tab/SearchEnginesTab.tsx`) | later (20) | with their menu items (D10); the parity remainder (#1243) |
| Advanced (82) | "Show new device alerts", "Connection volume controls", the Entrance sound section's rest (`AdvancedVoiceControls.tsx`) | later (2) | the voice sub-project's gaps (#142), not this sub-project's |
| Desktop (83) | "Hardware acceleration", "Use native title bar" (`AdvancedDesktopControls.tsx:149-250`) | later (20) | hardware acceleration is the parity remainder's (D27, #1243); the title bar is theme files and sharing's (18, D14, #1241) |
| Notifications (84) | Text-to-speech; custom sounds and per-sound volume | done | text-to-speech notifications implemented by read aloud; bounded device-local custom uploads and optional per-cue absolute gain with inheritance/reset (D15); individual previews use cue gain, whole-pack audition uses master |
| Shortcuts (85) | Rebinding every command, "Disable built-ins", "Sync keybinds" (`T/keybinds_tab/*`) | later (19) | keyboard (#1242, #937) |

## The other tabs

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Tabs (86) | Profile (`my_profile`) | done | existed before (Profile plan), `docs/parity/profile.md`. Screenshot `settings_profile`. Profile local time (#1094) and badges (#1095) are built. Partial: per-community profiles are the parity remainder's (20, D20; #1092) |
| Tabs (87) | Connections (`linked_accounts`): Bluesky, instance providers, domains (`T/LinkedAccountsTab.tsx`) | later (20) | on this instance only domain verification is on offer (§4.3); a placeholder; the parity remainder (#1243) |
| Tabs (88) | Fluxer Plutonium, Subscriptions, Payments, Gifts, Operator Pass | later (20) | not applicable on this instance: the Billing group is listed only where the instance offers premium features (`SettingsTab::listed`, the original's `shouldShowPremiumFeatures`; tests `billing_tabs_hidden_when_the_instance_says_so`, `billing_tabs_listed_when_premium_is_enabled`); there its two tabs are placeholders for the parity remainder (#1243). Operator Pass, Subscriptions and Payments have no tab here |
| Tabs (89) | Applications (`T/applications_tab/*`) | later (20) | a placeholder; the parity remainder (#1243) |
| Tabs (90) | Embed debugger, Design system (developer mode only) (`T/EmbedDebuggerTab.tsx`, `T/component_gallery_tab/`) | later (20) | listed only in developer mode, as the original (`UserSettingsModal.tsx:48-56`); placeholders; the parity remainder (#1243) |

## Settings search (#1252)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Search | The search field at the top of the settings navigation, "Search settings…" with its glass and "Clear search" (`app/app/components/dialogs/components/SettingsSearch.tsx`, `DesktopSettingsView.tsx:501-510`); Ctrl+F focuses it, Escape leaves it; while it holds a query the navigation lists the tabs with a match ("No settings found" without one) and the page is "Search results": "Found N results in M categories", a card per tab with its match count and first three matches, open until clicked (`AllSettingsRenderer.tsx`, `SettingsTabFilters.ts`); the matcher of `SU/SettingsSearchIndex.ts:149-273` | done | `ui/search.rs`, `crates/flaxative-core/src/settings_search.rs` (#1252): the field, the filtered navigation, the results and the empty state with the original's strings and scores. The rows found are built from the panels the pages are drawn from (`search::index`), so folded sections, rows a mask or permission hides, tabs not listed and the account pages behind the streaming privacy gate are not found; the guard tests `settings_search::every_row_a_page_draws_is_in_the_index_and_back` and `the_recorded_rows_are_in_the_index` fail when a page and the index disagree. Escape with the field left empties it, then closes the settings. Added: ↑ and ↓ in the field move a selection through the rows found, drawn as hovered, and Enter opens it, or the best row found with none selected (#1279; this client's buttons take no Tab focus, so the results are not reached with Tab as in the original). Screenshots `settings_search_empty`, `settings_search_results`, `settings_search_no_match`, each also `_light`. Simplified: an open card lists the rows found (label, section under it) instead of drawing the tab's page with the query highlighted, and a click on a row opens its tab scrolled to the row, marked for two seconds (pages here load their data when opened, and a text cannot be highlighted in part); no 300 ms wait after typing; Latin diacritics are ignored as well as case, and the rows within a card are ranked too; a row is found by its label, its description, the names of its choices and the original's hand-written keywords of its entry (`search_index/*Index.ts`, `ui/search_keywords.rs`, #1280; those of entries whose rows this client does not draw, and those naming a value, are left out); a section heading is a row of its own, found by its title, but the rows under it are not found by that title (`settings_search::score` does not read the section, as the original's `calculateMatchScore` does not) |

## Deliberate deviations (Settings spec §15)

- **D1.** Devices, Authorized apps and Blocked users stay in the navigation as well as behind
  "Manage".
- **D2.** "Require a passkey as your second factor" is not offered yet. It was not planned for
  fear of a lock-out from this client; since #1534 such an account signs in with "Sign in with
  your browser", so it is now `later (20)`.
- **D3.** No HDR section.
- **D4.** No "Use Fluxer Sans on Windows": the client always draws its bundled fonts.
- **D5.** "Auto" time and date mean the `en-US` forms: 12-hour everywhere.
- **D6.** "Turn on automatically when OBS or XSplit is detected" is off by default.
- **D7.** The Advanced tab is sections, not the original's searchable list.
- **D8.** Custom themes were absent, with a sentence saying so, until sub-project 18. Now one
  CSS theme can be imported (Themes, row 4); the sentence stays only where the client has
  nowhere to keep it.
- **D9.** The selection mode of Devices and Authorized apps (Shift+X) is check boxes.
- **D10.** The password field accepts up to 256 characters (the server's limit), not 128.
- **D11.** User names are not shortened by streaming privacy.

Also: the settings placeholders no longer name a sub-project; they say "Not available in
Flaxative yet." (spec §14).

## What was deferred to sub-project 7, and where it went (Settings spec §3.1)

| # | Deferred item | Where it is now |
| --- | --- | --- |
| D1 | Light theme | built (row 1) |
| D2 | Custom themes, custom CSS, the tray's custom CSS switch, the Quick CSS window | 18 (#1241): importing one CSS theme and turning it off from the tray are built (row 4), the rest is not |
| D3 | Theme links (`theme/…`) | 18 (#1241) |
| D4 | Gift links (`gift/<code>`) | not applicable (§4.3) |
| D5 | Typed `UserSettings` | built (Settings 1) |
| D6 | The placeholders "Coming in sub-project 7" | built or re-owned; they now say "Not available in Flaxative yet." |
| D7 | Streaming privacy; the overlay and game activity follow it | built (row 18) |
| D8 | Pop-out windows | 13 (#1236; #994, #182) |
| D9 | Recording voice messages | built in 15 (#1238; `docs/superpowers/specs/2026-12-04-fluxer-native-voice-messages-design.md`, `docs/superpowers/plans/2026-12-04-fluxer-native-voice-messages.md`, `docs/acceptance/voice-messages.md`) |
| D10 | Search engines, translators, reverse image search | 20 (#1243) |
| D11 | Guild soundboard tab, forum and media channel settings, guild folders | not user settings: sub-project 10, or 20 for guild folders (#1243) |
| D12 | Camera backgrounds and blur | 20 (#1243), its own issue #993 |
| D13 | Rebinding every command, keybind sync, message keyboard mode | 19 (#1242; #937) |
| D14 | Custom title bar, "Use native title bar" | 18 (#1241) |
| D15 | Custom notification sounds, per-sound volume | built; device-local |
| D16 | "Activity sharing" | built (row 47) |
| D17 | Text to speech | built by 16 (#1239; #928) |
| D18 | Compact display, message-group spacing, zoom keys | built (rows 9, 10, 12) |
| D19 | The Account tab | built (rows 24–38) |
| D20 | Per-community profiles, time zone, badges | 20 (#1243; #1092, #1094, #1095) |
| D21 | Developer-mode menu items, "Copy build info", "Copy voice diagnostics" | the switch, "Copy build info", "Copy voice diagnostics" (#1226) and "Copy device ID" built (row 70); the "Debug …" dialogs built (#1243) |
| D22 | "Switch accounts" | built by Multiple instances and accounts (sub-project 14, #1278, Multi-instance 22): deviation, it opens the Accounts tab (`docs/parity/multi-instance.md`) |
| D23 | Favourites | 20 (#1243) |
| D24 | "Hide messages from blocked users", the faded option for muted channels, unread badge customization | the first two built (rows 71, 16); the third 20 (#1243) |
| D25 | Spellcheck, full i18n | 17 (#1240) |
| D26 | Mature-content gate | 20 (#1243) |
| D27 | Hardware acceleration, portable mode, jump list, the shell's other `later (7)` rows; stats for nerds; the overlay, activity and camera `later (7)` rows | 20 (#1243), each row keeping its issue |

## New strings

Every string of this sub-project that is not the original's (Settings spec §6.3, §8.2, §8.5,
§10.2, §14), with where it is. Every other string a page shows is copied from the original's
English source; each PR lists them with file and line.

| String | Where | Why |
| --- | --- | --- |
| Not available in Flaxative yet. | `crates/flaxative-ui/src/screens/settings/placeholder.rs:11` (`placeholder::TEXT`), Settings 23 | a placeholder names no sub-project (§14) |
| Custom themes are not available in Flaxative yet. | `crates/flaxative-ui/src/screens/settings/themes.rs:63` (`themes::CUSTOM_THEMES`), Settings 12 | the Themes page in place of rows 3–6 (§6.3), only where a theme cannot be kept |
| Custom theme; "Use a CSS theme made for Fluxer. It stays on this device, and what it links to on the web is downloaded only when you ask."; the rows, buttons, counts and problems under it | `crates/flaxative-ui/src/screens/settings/custom_theme.rs:39-64` and `crates/flaxative-ui/src/user_theme.rs`, sub-project 18 | the page of this client's own import (§6.3); the original's "Your themes" lists several themes and has no report |
| Change your password in the web app. | `crates/flaxative-core/src/settings/account.rs:44` (`account::CHANGE_PASSWORD_IN_WEB_APP`), Settings 13 | the password row on an email-identity instance (§8.2) |
| Add passkeys in the web app. | `crates/flaxative-core/src/settings/security.rs:51` (`security::ADD_PASSKEYS_IN_WEB_APP`), Settings 13 | in place of "Add passkey" (§8.5) |
| Your desktop does not report a reduced motion preference, so use the switch below. | `crates/flaxative-ui/src/screens/settings/accessibility.rs:125` (`accessibility::SYNC_UNAVAILABLE`), Settings 19, reworded by Settings 23 | the sync switch's description where the desktop reports nothing (§10.2; since #1234 only macOS, a portal without the key, or no portal) |
| While this is on, Flaxative reads the names of the programs running on this computer every 15 seconds to look for OBS or XSplit. It is off until you turn it on. | `crates/flaxative-ui/src/screens/settings/streamer.rs:56` (`streamer::AUTO_ENABLE_DESCRIPTION`), Settings 22 | says plainly what the automatic switch reads (§11, D6) |
| Detection is turned off for this run of Flaxative. / Detection is turned off by the --no-games option. / Detection is not available on this system. / Detection stopped after an error. Turn it off and on again to retry. | `crates/flaxative-ui/src/screens/settings/streamer.rs:159-163` (`streamer::unavailable_sentence`), Settings 22 | why the automatic switch sees nothing (the sandboxed and no-`/proc` cases reuse game activity's sentences) |
| Open the set-up again: the secret is gone. | `apps/flaxative/src/account_rt.rs:296`, Settings 14 | an error shown only if a code arrives with no prepared secret, which the core's machine does not allow |
| Saved: / Saved to Downloads: / Could not save: (each followed by the file's name) | `crates/flaxative-core/src/chat/attachment_actions.rs:64-66`, #1218 (not a plan task) | the original shows a download's end in a Downloads panel this client does not have |

Reused, not new: "Enter a date as YYYY-MM-DD HH:MM." (the data-request wizard's date fields,
`crates/flaxative-ui/src/screens/main/members_page/date_range.rs:31`, Server administration).

## Follow-ups

| Sub-project | Issue |
| --- | --- |
| 13 Pop-out windows | #1236 (with #994; the question #182) |
| 14 Multiple accounts | #1237, built as Multiple instances and accounts (#1278; `docs/parity/multi-instance.md`, `docs/acceptance/multi-instance.md`) |
| 15 Voice messages | #1238, built (voice messages spec and plan of 2026-12-04; `docs/acceptance/voice-messages.md`) |
| 16 Read aloud | #1239 (with #928), built (`docs/acceptance/read-aloud.md`) |
| 17 Interface language and spellcheck | #1240 |
| 18 Theme files and sharing | #1241 |
| 19 Keyboard | #1242 (with #937, #938) |
| 20 Parity remainder | #1243 (with #142, #993, #994, #1092, #1094, #1095 and the rows' own issues) |

Open issues of this sub-project's own work: #1209 (what is left of the original's
`.theme-light` component rules: the rules that need a dark-theme change first), #1169 (flaky tests).
