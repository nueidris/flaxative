# Daily use parity

Where the native client stands on every item of the original client that the Daily use
sub-project (8) covers (Daily use spec §3 "What the original does", built as spec §8 "UI"),
at the end of its UI work (Daily use plan, Task 40): every item of §3, each menu row of §3.2
and each keybind of §3.7. The per-setting list is `docs/parity/settings.toml` (its owner-8
entries); `docs/parity/voice.md`, `docs/parity/screenshare.md` and `docs/parity/textchat.md`
are the same view of the voice, screen-share and text-chat UI.

Status is one of:

- `done`: built; the last column names the native module and its screenshot test, and after
  "Partial:" what of the original is still missing, with its `follow-up` issue.
- `later (N)`: built by sub-project N of the program overview (5 = Camera, 6 = Desktop
  shell, 10 = Server administration: content and records, 13–20 = the follow-ups of User settings, Settings spec §4.2, with 20 = the parity remainder). The
  guild-administration rows were built by sub-project 9 (`serveradmin.md`, which lists them
  item by item). Spec §3.2's "O" rows are these: omitted from the menus, not
  shown disabled.
- `not planned`: will not be built; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks this table as it checks the
other three: every row has a status, a `later` names its sub-project, a `not planned` gives a
reason, and no row is left `later (8)` now that sub-project 8 has built its UI.
`crates/flaxative-ui/tests/screenshot_suite.rs` checks that every daily-use screenshot
(`DAILYUSE_SCREENS`) is named here. Fork paths as in the spec (`AM/` =
`fluxer_app/src/components/uikit/context_menu/`, `feat/` = `fluxer_app/src/features/`, `S/` =
the server's schemas); native paths under `crates/flaxative-ui/src/` unless they name another
crate; screenshots are the golden images of `crates/flaxative-ui/tests/screenshots.rs`, with a
reference copy in `docs/screenshots/`. Menus are `flaxative_core::menus::MenuModel`s built in
`flaxative-core/src/menus/` and drawn by `widgets/context_menu.rs` from
`screens/main/menus/`.

"Copy … ID" rows copy through `UserAction::CopyId` and show their toast (#597, fixed). The
lightbox's "Copy link" toasts "Link copied to clipboard" over the lightbox, and Ctrl+Shift+L
"Copied to clipboard" when there is a channel to copy (#638, fixed; `tests/copy_toasts.rs`).

## Persistence and trusted domains (spec §3.1)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Persistence | Drafts per channel, kept across restarts (`MessagingDrafts.ts`) | done | `[chat.drafts]` in `settings.toml` (Daily use 7, `flaxative-platform/src/settings.rs`); the draft echo race is fixed (Daily use 22b, #400) |
| Persistence | Recent searches per guild (DMs per channel), 10 kept, 5 shown (`SearchHistory.ts`, `ChannelSearch.ts:169-179`) | done | `[chat.recent_searches]` (Daily use 7, spec §17 Q3) |
| Persistence | Search dates in the local time zone (#315) | done | `LocalSettings::utc_offset_minutes` read at load, `flaxative-core/src/chat/search.rs` (Daily use 7) |
| Persistence | Chat settings survive a restart (#371) | done | `[chat]` table (Daily use 7) |
| Persistence | `selectedChannelIds` (last channel per community and per DM list) and `recentlyVisitedChannels` (≤ 20) (`SelectedChannel.ts:30,55`) | done | `[navigation]` table (Daily use 7), read by the guild switch and the quick switcher (Daily use 19, 20, 35) |
| Persistence | `Location.lastLocation`: the start goes back to the place on screen at the last quit; an unreachable one is abandoned (`Location.ts`, `useLastLocationPersistence.ts`, `RootComponent.tsx`, `ChannelRouteReachability.ts`) | done | `[navigation] last_location`, restored at the first `READY` that has it (#615) |
| Trusted domains | Synced `user_settings.trusted_domains`, `"*"` = trust everything, written with `PATCH /users/@me/settings` | done | `flaxative-core/src/chat/links.rs` (Daily use 22c, spec §17 Q2): the local list merged into the synced one once |
| Trusted domains | Built-in trusted hosts (fluxer.app, fluxer.com, fluxer.dev, fluxerstatus.com and their `*.`, fluxer.gg, fluxer.gift, the instance's endpoint hosts) | done | Daily use 22c; the marketing and gift endpoints since #578 |
| Trusted domains | Advanced → Chat "Trust all external links" with its confirm both ways | done | `screens/settings/advanced_chat.rs` (Daily use 37c, #417); screenshot `settings_advanced_chat` |

## Context menus (spec §3.2)

### The menu widget

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Menu widget | `width: max-content` between 13 rem and 21.5 rem, labels on one line with an ellipsis (`ContextMenu.module.css:18-43`, #367, #443) | done | `widgets/context_menu.rs` (Daily use 8); screenshots `context_menu_long_labels`, `stream_menu` (the "Audio sources: Entire system" row on one line) |
| Menu widget | Hint rows (wrapping at 20 rem), disabled items, submenu triggers that act on click | done | `widgets/context_menu.rs`; screenshot `context_menu_hint_row` |
| Menu widget | Groups with one separator each, never leading, trailing or doubled (`AM/MenuGroup.tsx:22-23`) | done | `flaxative-core/src/menus/mod.rs` |
| Menu widget | Opens 4 px from the cursor, submenus 10 px, 12 px from the window's edges (`ContextMenu.tsx:66-68`); stable placement and hover intent | done | `widgets/context_menu.rs` (Daily use 8, #594). Partial: collision avoidance is flip + shift, base-ui's default not verified (#635) |
| Mute submenu | "For 15 minutes" … "For 3 days", "Until I turn it back on"; the parent row mutes indefinitely; "Unmute …" with "Muted until {datetime}" / "Muted" when muted (`MuteTargetMenuItem.tsx`, `TimeWindowPresets.ts:82-139`) | done | `flaxative-core/src/menus/mute.rs` (Daily use 17); screenshot `channel_menu_mute_submenu` |

### (a) Text channel row (`AM/ChannelContextMenu.tsx:26-89`)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Channel menu | Mark as read (unread when opened) | done | `flaxative-core/src/menus/channel.rs` (Daily use 17, 29); screenshot `channel_menu` |
| Channel menu | Add to favorites / Remove from favorites | later (20) | favourites are not built; the parity remainder (Settings spec §4.2, #1243) |
| Channel menu | Invite people (can invite, not a forum) | done | opens the invite modal (Daily use 34b); screenshot `channel_menu` |
| Channel menu | Follow channel (announcement, can follow) | done | the follow modal of Text chat 48 |
| Channel menu | Open link / Copy link (link channels) | done | `menus/channel.rs` |
| Channel menu | Copy channel link, toast "Channel link copied" | done | `Effect::Clipboard` (Daily use 17); screenshot `channel_menu` |
| Channel menu | Mute channel ▸ / Unmute channel | done | screenshot `channel_menu_mute_submenu` |
| Channel menu | Notification settings | done | the guild's notification settings modal (Daily use 30) |
| Channel menu | Show new posts as unread (forum checkbox) | later (20) | forum read preferences; the parity remainder (Settings spec §4.2, #1243) |
| Channel menu | Edit channel, Duplicate channel (MANAGE_CHANNELS) | done | Server admin 20, 27, 29 (`flaxative-core/src/menus/channel.rs`); screenshot `channel_menu_admin`; the screens in `serveradmin.md` |
| Channel menu | Debug channel, Reset mature content agreement state (developer mode) | done | "Debug channel" before "Copy channel ID"; `flaxative-core/src/record_debug.rs`, `screens/main/modals/record_debug.rs`: the record as indented JSON (the wire form, not the web model's `toJSON()`) in a JSON code block, test `settings_advanced_rows::debug_dialogs_only_in_developer_mode` (#1243). Partial: "Reset mature content agreement state" waits for the mature-content gate (the parity remainder, #1243) |
| Channel menu | Copy channel ID (always) | done | |
| Channel menu | Delete channel (MANAGE_CHANNELS) | done | Server admin 20, 27; screenshots `channel_menu_admin`, `delete_channel_confirm` in `serveradmin.md` |
| Channel menu | Delete my messages | later (10) | Server administration spec §16: needs its identity check, not administration of a community |

### (b) Voice channel row

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Voice channel menu | Open chat (the voice channel's text chat without joining) | done | `menus/channel.rs` (Daily use 17, 29) |
| Voice channel menu | Start P2P call (rollout-gated) | not planned | the native client has no P2P voice |
| Voice channel menu | The text channel's rows (a) | done | as (a) |

### (c) Category header (`AM/CategoryContextMenu.tsx:19-42`)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Category menu | Mark as read (always shown, disabled when nothing is unread; acks every child) | done | `flaxative-core/src/menus/channel.rs` (Daily use 17); screenshot `category_menu` |
| Category menu | Collapse category / Expand category; Collapse all categories / Expand all categories (synced `collapsed`) | done | screenshot `category_menu` |
| Category menu | Edit category, Delete category | done | Server admin 20, 27, 29; screenshots `category_menu_admin`, `delete_category_confirm` in `serveradmin.md` |
| Category menu | Reset mature content agreement state, Debug channel | done | "Debug channel" before "Copy category ID"; `flaxative-core/src/record_debug.rs`, `screens/main/modals/record_debug.rs`: the record as indented JSON (the wire form, not the web model's `toJSON()`) in a JSON code block, test `settings_advanced_rows::debug_dialogs_only_in_developer_mode` (#1243). Partial: "Reset mature content agreement state" waits for the mature-content gate (the parity remainder, #1243) |
| Category menu | Copy category ID (always) | done | |
| Category menu | Mute category ▸ / Unmute category | done | screenshot `category_menu` |

### (d) Guild icon and header (`AM/GuildContextMenu.tsx:22-50`)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Guild menu | Mark as read (if unread; bulk ack) | done | `flaxative-core/src/menus/guild.rs` (Daily use 17, 29); the rail icon and the sidebar's guild name; screenshot `guild_menu` |
| Guild menu | Invite members | done | the invite modal (Daily use 34b) |
| Guild menu | Community settings ▸ | done | Server admin 20, 23, 27 (`flaxative-core/src/menus/guild.rs`); screenshot `guild_menu_settings_submenu`; the tabs in `serveradmin.md` |
| Guild menu | Create channel, Create category (MANAGE_CHANNELS in the guild) | done | `flaxative-core/src/channel_create.rs`, `flaxative-ui/src/screens/main/modals/channel_create.rs` (#663, pulled forward from 7); screenshots `channel_create`, `category_create` |
| Guild menu | Notification settings | done | the notification settings modal (Daily use 30) |
| Guild menu | Privacy settings | later (10) | per-community member privacy, a user-side setting (Server administration spec §16) |
| Guild menu | Edit community profile | done | on every server (Community profiles 7, 12; #1092): Settings → Profile with that community as the scope; on a server with member cosmetics their sheet first, whose "Edit in Profile settings" leads there (`docs/parity/profile.md`, "The community profile") |
| Guild menu | Hide muted channels (checkbox, the guild's `hide_muted_channels`) | done | screenshot `guild_menu` |
| Guild menu | Delete my messages | later (10) | Server administration spec §16: needs its identity check, not administration of a community |
| Guild menu | Leave community (not the owner) | done | the leave modal (Daily use 33, 34b) |
| Guild menu | Debug community, Reset mature content agreement state | done | "Debug community" in its own group before "Copy community ID"; `flaxative-core/src/record_debug.rs`, `screens/main/modals/record_debug.rs`: the record as indented JSON (the wire form, not the web model's `toJSON()`) in a JSON code block, test `settings_advanced_rows::debug_dialogs_only_in_developer_mode` (#1243). Partial: "Reset mature content agreement state" waits for the mature-content gate (the parity remainder, #1243) |
| Guild menu | Copy community ID | done | |
| Guild menu | Mute community ▸ / Unmute community | done | screenshot `guild_menu` |
| Guild menu | Join, Stop previewing (while previewing) | later (20) | no guild preview: invites join directly (spec §13, §17 Q11); the parity remainder (Settings spec §4.2, #1243) |

### Creating channels and categories (#663, pulled forward from 7)

Verified against the fork's `main` (`ba98441b`, the checkout `fluxer-soundboard`):
`ChannelCreateModal.{tsx,module.css}`, `CategoryCreateModal.tsx`,
`ChannelCreateModalUtils.ts`, `ForumChannelTypeOptions.ts`, `ChannelListContextMenu.tsx`,
`ChannelItem.tsx`, `GuildMenuData.tsx`; the server's `ChannelOperationsService.ts`
`createChannel` for the devserver.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Channel list menu | Right press on the channel list's empty area: Hide muted channels; Create channel, Create category (MANAGE_CHANNELS); Invite people | done | `flaxative-core/src/menus/guild.rs` `channel_list`, `sidebar.rs` |
| Category row | "+" while hovered, tooltip "Create channel" (MANAGE_CHANNELS in the category): Create channel under it | done | `sidebar.rs` `create_button` |
| Category menu | Create channel | not planned | the original's category menu has no such row (the issue named it; the "+" of the row is the way) |
| Create channel modal | Channel type: Text, Voice, Announcement, Link; Forum and Media in a guild with threads; each with its icon and line | done | screenshot `channel_create` |
| Create channel modal | Channel name (100 characters, the type's icon in the field); URL of a link channel (1024 characters, a URL); the browser's "Please fill out this field." / "Please enter a URL." | done | screenshot `channel_create` |
| Create channel modal | The server's refusal under the name (its message, the fields' messages of a validation refusal, else "An unexpected error occurred. Try again.") | done | `flaxative-core/src/channel_create.rs`; `fluxer-api` joins `errors[].message` as `extractErrorMessage` |
| Create channel modal | After creation: the modal closes and a text, voice, announcement, forum or media channel opens once its `CHANNEL_CREATE` is in | done | `flaxative-core/src/channel_create.rs` |
| Create channel modal | "Private channel" switch and its "Add members or roles" step (permission overwrites) | done | `flaxative-core/src/channel_create.rs`, `screens/main/modals/channel_create.rs` (#776): the switch (not for a link), "Next", the roles and members with checkboxes (the add popout's search, 25 members), "Skip" / "Create channel", "Go back"; VIEW_CHANNEL (and CONNECT for voice) for the picks and the user, denied to @everyone; screenshot `channel_create` |
| Create category modal | Name (100 characters), Cancel, Create category | done | screenshot `category_create` |
| Guild header popout | Create channel, Create category in the header's dropdown (`GuildHeaderPopout.tsx`) | later (20) | the native header has no dropdown yet; its right press opens the guild menu, which has both rows; the parity remainder (Settings spec §4.2, #1243) |

### (e) User and member (`AM/GuildMemberContextMenu.tsx:77-375`, `AM/UserContextMenu.tsx`)

Opened from member rows, message authors (avatar and name), user mentions, reply authors and
DM rows; the voice participant menu keeps its own rows and gained Mention and Message (#476),
View profile, Start voice call, Add note, Change friend nickname, the friend rows and Block /
Unblock (#636).

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| User menu | View profile | done | `flaxative-core/src/menus/user.rs` (Daily use 18, 31); screenshot `member_menu` |
| User menu | Mention (channel context with SEND_MESSAGES) | done | inserts into the composer; screenshot `member_menu` |
| User menu | Message, or "Open DM" with a confirm when blocked | done | screenshot `member_menu` |
| User menu | Start voice call (not self, not a bot, no call with them) | done | `menus/user.rs` |
| User menu | Add note (opens the profile with the note focused) | done | `UserAction::AddNote` opens the full profile on its Overview with `focus_note`; once its note is known the note is edited, its text kept, and takes the keyboard (`profile_modal::State::sync`, #629) |
| User menu | Change friend nickname (friend) | done | `modals/friend_nickname.rs` (Daily use 31); waits for the server, then "Nickname updated" (#633) |
| User menu | Change nickname | done | Server admin 13, 20, 27 (`flaxative-core/src/menus/user.rs`, `modals/nickname.rs`); screenshots `member_menu_moderation`, `nickname_modal` in `serveradmin.md` |
| User menu | Invite to community ▸ (communities the user is not in) | done | `menus/user.rs` |
| User menu | Add friend / Friend request sent / Remove friend / Accept + Ignore friend request | done | confirms per `social::confirm_rule` (spec §3.5 table); screenshots `member_menu`, `block_confirm` |
| User menu | Report message (opened from a message, `canReportMessage`) | done | the report modal (Daily use 39) |
| User menu | Block / Unblock (danger) | done | confirm, Shift skips; screenshot `block_confirm` |
| User menu | Staff controls | later (20) | staff tools; the parity remainder (Settings spec §4.2, #1243) |
| User menu | Remove from thread | done | in the thread members popout (Text chat 46) |
| User menu | Transfer ownership, Timeout / Remove timeout, Kick member, Ban member | done | Server admin 13, 19, 20, 27, 33; screenshots `member_menu_moderation`, `timeout_modal`, `kick_confirm`, `ban_modal`, `transfer_ownership_modal` in `serveradmin.md` |
| User menu | Roles ▸ | done | a read-only list without MANAGE_ROLES, screenshot `member_menu_moderator`; checkboxes with it (#640, Server admin 27), screenshot `member_menu_roles_checkboxes` in `serveradmin.md` |
| User menu | Debug user, Debug member | done | `menus/user.rs` `advanced`: "Debug user" and, for a member, "Debug member" before "Copy user ID"; `flaxative-core/src/record_debug.rs`, `screens/main/modals/record_debug.rs`: the record as indented JSON (the wire form, not the web model's `toJSON()`) in a JSON code block, test `settings_advanced_rows::debug_dialogs_only_in_developer_mode` (#1243) |
| User menu | Copy user ID (always) | done | |
| User menu | Group DM: Remove from group (owner) | done | `menus/user.rs`, moved from Text chat's DM member list |
| User menu | Group DM: Change group nickname, Make group owner | later (10) | group DM administration (Server administration spec §16) |
| User menu | System users: only View profile and Copy user ID | done | `menus/user.rs` |

### (f) DM rows (`AM/DMContextMenu.tsx`, `AM/GroupDMContextMenu.tsx:108-131`)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| DM menu | Mark as read | done | `flaxative-core/src/menus/dm.rs` (Daily use 18, 31) |
| DM menu | Favourites | later (20) | favourites are not built; the parity remainder (Settings spec §4.2, #1243) |
| DM menu | View profile, Voice call, Add note, Change friend nickname | done | screenshot `dm_menu` |
| DM menu | Pin DM / Unpin DM (`/users/@me/channels/{id}/pin`) | done | screenshot `dm_menu`; the runtime of Daily use 28 |
| DM menu | Invite to community ▸, the relationship row ("Remove friend" in danger), Block / Unblock | done | screenshot `dm_menu` |
| DM menu | Delete my messages | later (10) | Server administration spec §16: needs its identity check |
| DM menu | Close DM (confirm "Close your DM with {displayName}? You can reopen it anytime.") | done | screenshot `dm_menu`; the DM list's X closes at once (`useDMListItemHandlers.tsx:139-143`) |
| DM menu | Developer items | done | `menus/dm.rs`: "Debug user" and "Debug channel" in their own group before the copy rows; `flaxative-core/src/record_debug.rs`, `screens/main/modals/record_debug.rs`: the record as indented JSON (the wire form, not the web model's `toJSON()`) in a JSON code block, test `settings_advanced_rows::debug_dialogs_only_in_developer_mode` (#1243) |
| DM menu | Copy user ID, Copy channel ID | done | screenshot `dm_menu` |
| DM menu | Mute @{name} ▸ / Unmute @{name} | done | the `@me` scope's `channel_overrides`; screenshot `dm_menu`; a muted DM row is drawn muted (`.dmItemMuted`: `--text-tertiary-muted`, opacity 0.5; #633) |
| Group DM menu | Mark as read, Pin group DM / Unpin group DM, Leave group, Copy channel ID, Mute {groupName} ▸ | done | screenshot `group_dm_menu`; "Leave group" opens the leave confirm (screenshot `leave_group_confirm`) |
| Group DM menu | Edit group, Invites (group invites modal) | later (10) | Edit group is in the DM header (Text chat 32); group invites are group DM administration (Server administration spec §16) |
| Group DM menu | Favourites, Delete my messages, Debug channel | later (20) | Partial: "Debug channel" is built (the DM menu's row, #1243); favourites and "Delete my messages" as the 1:1 DM's rows; the parity remainder (Settings spec §4.2, #1243) |

### (g) Message menu

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Message menu | Report message (danger, last of the danger group, `canReportMessage`: SENT, not own, author not system, not a crosspost with a deleted source, DEFAULT or REPLY) | done | `flaxative-core/src/chat/actions.rs` (Daily use 23), the report modal (Daily use 39); no Block in the message menu, as the original |

## Status and custom status (spec §3.3)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Status popout | Rows Online, Idle, Do not disturb, Invisible with DND's and Invisible's descriptions and a 14 px status dot (`UserAreaPopout.tsx`) | done | `screens/main/status_popout.rs` (Daily use 32); screenshot `status_popout`. Partial: a compact card, not the original's full profile card, 8 px offset instead of 12 (#635) |
| Status popout | Expiry submenu ("Until I change it", "For 15 minutes" … "For 3 days"); a click on the row sets it with no expiry | done | screenshot `status_popout`; the submenu opens after a 200 ms hover (#598) |
| Status popout | "Set a custom status", "Edit profile", "Copy user ID" | done | `screens/main/status_popout.rs`; "Edit profile" opens Settings → Profile, the profile form (`docs/parity/profile.md`) |
| Status popout | "Switch accounts", "Copy build info", "Copy voice diagnostics" | done | "Copy build info" and "Copy voice diagnostics" in developer mode (Settings 20, #1226, `screens/main/status_popout.rs`; the latter copies what `--debug-info` prints, with "In a call" under it while connected; screenshots `settings_advanced_developer` for the switch, `status_popout_developer`). "Switch accounts": deviation (multi-instance spec §6.3, §15; Multi-instance 22): it opens Settings → Accounts instead of the original's account switcher modal, also with one account (screenshot `status_popout_switch_accounts`; `docs/parity/multi-instance.md`) |
| Status write | `PATCH /users/@me/settings {status, status_resets_at, status_resets_to}` and the client's reset timer (`StatusExpiry.ts:109-139`) | done | `flaxative-core/src/presence.rs` (Daily use 14). Partial: an unrelated settings answer can drop a pending status write (#569) |
| Custom status | Modal "Set your status": text ≤ 128, emoji, "Clear custom status", "Clear after" (default 24 hours, finite ones with " (today at 14:30)"), "Update my status" (`CustomStatusModal.tsx`) | done | `modals/custom_status.rs` (Daily use 32); screenshot `custom_status_modal`. A Unicode `emoji_name` sent as a shortcode is shown as its emoji (`presence::CustomStatusView`, #546). Partial: no profile preview (#635) |
| Presence | Gateway op 3 `{status, afk, mobile, custom_status}`, in IDENTIFY and re-sent after RESUMED | done | `flaxative-core/src/presence.rs`, `fluxer-gateway` (Daily use 6, 14, 28); within the gateway's budget of 5 op 3s per 20 s per connection, a frame that does not fit held and the latest sent when room frees, the last slot kept for removals (#1154, `presence::OP3_BUDGET`) |
| Presence | Idle after 10 minutes without input (desktop: the OS idle time), only over Online; `afk` after `afk_timeout` | done | `flaxative-platform` idle probe (Daily use 27, spec §17 Q4): `GetLastInputInfo`, Mutter / ScreenSaver idle time, the Wayland compositor's `ext-idle-notify-v1` (#1008: KDE Plasma on Wayland), else window input. Deviation (#1008): the user's own voice sent in a call (voice activity behind an open gate or push-to-talk held, not muted or deafened) also restarts the clock of `idle` and `afk` (`Voice::transmitting_voice`, `presence.rs`); the original (`features/ui/state/Idle.ts`) counts input only |
| Presence | Expired custom statuses hidden at `expires_at` | done | `flaxative-core/src/presence.rs` |
| Custom status | Shown in the user area, member rows, DM rows, friend rows, profile popout and modal | done | screenshots `member_list_custom_status`, `friends_online`, `profile_popout_full`. Without a custom status the user area shows the status's name (#599); DM rows load and draw a community emoji (#600) |
| Status colours | online, idle, dnd, offline (`color-system.css:55-58`), invisible as offline | done | generated theme tokens |

## Muting and notification settings (spec §3.4)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Model | `UserGuildSettings` with `channel_overrides` keyed by channel, levels NULL … INHERIT, client defaults (`UserGuildSettings.ts:67-87`) | done | `fluxer-proto` (Daily use 1), `flaxative-core/src/notif_settings.rs` (Daily use 12). Partial: INHERIT/NULL fall back to ALL_MESSAGES, not the guild's default level (#558, #570) |
| Writes | `PATCH /users/@me/guilds/{id}/settings` (and `@me` for DMs), the whole `channel_overrides` map, `selected_time_window` in ms (spec §17 Q10) | done | `fluxer-api` (Daily use 4), `notif_settings.rs` (Daily use 12). One write per scope on its way: the next waits for its answer (merged with any others made meanwhile), so the server applies them in order; a settings row older than the last (`version`) is dropped |
| Expiry | Mutes end at `end_time` (local timers); expired mutes dropped on load | done | `notif_settings.rs` |
| Notification settings modal | "Mute {guildName}", "All messages" / "Only mentions" / "Nothing", "Suppress @everyone and @here", "Suppress all role mentions", "Mobile push notifications", "Notification overrides" table (`GuildNotificationSettingsModal.tsx`) | done | `modals/notification_settings.rs` (Daily use 30); screenshot `notification_settings_modal`. Partial: the picker is not searchable and only the wide layout is drawn (#635) |
| Notification settings modal | "Unread badges" (needs the advanced unread-badge option) | later (20) | the advanced unread-badge option (Settings spec row 79); the parity remainder (Settings spec §4.2, #1243) |
| Notification settings modal | Reply mention preference (saved through the member profile) | later (20) | per-guild member profiles (#1092); the parity remainder (Settings spec §4.2, #1243); a member's preference is read (it decides a reply's mention before the account's), with no control to set one's own |
| Channel rows | A muted channel shows no unread dot, mention badges still show, the row at opacity 0.5 (`ChannelItem.module.css:175,272`) | done | `sidebar.rs` (Daily use 13, 30); screenshot `sidebar_muted_channels` |
| Channel rows | The accessibility "faded" option for muted channels | done | Appearance → Channel list: "Show unread indicator on muted channels" (Settings 12, the synced `show_faded_unread_on_muted_channels`); screenshots `settings-appearance`, `sidebar_muted_channels` |
| Guild pill | Muted channels don't count as unread, mentions still do; tooltip with a BellSlash and "Muted" / "Muted until {datetime}" (`GuildListItemTooltip.tsx:216-229`) | done | `guild_rail.rs` (Daily use 13, 30) |
| Guild pill | Unread message count in place of the pill | done | **Flaxative and fork addition, not in upstream** (unread counts spec `docs/superpowers/specs/2026-12-07-flaxative-unread-counts-design.md`): needs `unread_counts` in READY's `gateway_features` (Charles's fork, `feat-unread-counts`); without it the pill. A community that is not selected and whose channels' counts are all known shows "1" to "99", then "99+", in a 16 px tab on the left edge where the pill was; the selected one keeps its bar, muted channels do not count, the mention badge is unchanged, DMs never take a number (spec §8). `guild_rail.rs` (`left_edge`, `count_tab`), `flaxative_core::unread_counts`; `tests/unread_count_tab.rs`, `apps/flaxative/tests/unread_counts_acceptance.rs`; screenshots `rail_unread_counts`, `light_rail_unread_counts`, `rail_unread_counts_voice`, `rail_unread_counts_accounts` |
| Guild pill | Voice badge on the icon's upper corner while somebody is in one of the community's voice channels: the screen share icon when somebody shares, else the camera when one is on, else the speaker (`SpeakerHighIcon`); nothing for members merely online (`sidebar_nav/VoiceBadge.tsx`, `GuildListItem.tsx:342`); the same badge on a rail DM whose call has somebody in it (`GuildListDMItem.tsx:197`) | done | `guild_rail.rs`, `selectors::guild_voice_badge`, `selectors::dm_voice_badge` (#1579); screenshots `voice_user_limit_badge`, `sidebar_live`. Partial: folders (`GuildFolderItem.tsx:269`) are not modelled, the rail has none |
| Hide muted channels | Muted channels and categories hidden unless selected, connected or with a visible unread; per guild | done | `flaxative-core/src/selectors/sidebar.rs` (Daily use 13); the guild menu's checkbox |
| Hide muted channels | "Hide muted channels by default" is the synced `default_hide_muted_channels`, with the "apply to every community?" confirm (`AdvancedChatControls.tsx:650-710`) | done | Daily use 22c, 37c (spec §17 Q8); screenshot `settings_advanced_chat` |
| Desktop notifications | None for own messages, a blocked author, DND, `SUPPRESS_NOTIFICATIONS`; thread levels; mute at any level; levels; suppress @everyone / roles; DMs count as mentions unless muted (`Notification.ts:187-256`) | done | `flaxative-core/src/notifications.rs` (Daily use 13) |

## Relationships and the friends page (spec §3.5)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Relationships | `GET`/`POST`/`PUT`/`DELETE`/`PATCH /users/@me/relationships…`, `RELATIONSHIP_ADD/UPDATE/REMOVE` | done | `fluxer-api` (Daily use 5), `flaxative-core/src/social.rs` (Daily use 15), runtime (Daily use 28) |
| Friends page | "My friends", tabs "Online", "All", "Pending" (badge), "Add friend"; search on every tab but Add; sections "{title} — {count}" (`DMFriendsView.tsx`) | done | `screens/main/friends/` (Daily use 33); screenshots `friends_online`, `friends_pending`; the DM list's "Friends" entry has the pending badge and is the selected row while the page covers a DM (#633) |
| Friends page | Empty states ("This friends list needs more power", …, "No pending requests") | done | screenshot `friends_empty` |
| Friends page | Rows: 36 px avatar with status, name, tag, custom status or status label; Send message / More (Start voice call, Remove friend); Accept / Ignore; Cancel | done | `friends/list.rs` |
| Friends page | More → Start video call | done | `friends::more_menu` (Camera 14): starts the call, the camera stays off, as the original |
| Friends page | "Active now" sidebar | not planned | it lists friends' voice activity and games; the client has no activities (spec §17 Q7) |
| Add friend | "You can add friends with their username.", `Username#0000`, "Send request", the error strings by API code (`AddFriendForm.tsx`) | done | `friends/add.rs`; screenshot `friends_add` |
| Confirms | Accept, Ignore, Cancel, Remove friend, Block, Unblock with the original's strings, per action and surface; Shift skips only where the original passes `bypassConfirm` (spec §3.5 table) | done | `flaxative-core/src/social.rs` (`confirm_rule`), `message_actions/confirm.rs` generalised (Daily use 15, 33); screenshot `block_confirm` |
| Friend nicknames | "Change friend nickname" modal, "Clear nickname", 32 characters; shown in place of the global name | done | `modals/friend_nickname.rs` (Daily use 31); "Save" waits for the server's answer, then the "Nickname updated" toast and the modal closes; refused, it stays open (#633) |
| Blocked users | Settings "Blocked users": empty state, rows with Unblock and a more menu (View profile, Copy username, Copy user ID) | done | `screens/settings/blocked_users.rs` (Daily use 33); screenshot `blocked_users` |
| Blocked effects | Blocked authors never mention; the blocked DM barrier; "Open DM" with a confirm | done | Daily use 15, 22b, 37b; screenshot `composer_blocked_barrier` |
| Blocked effects | Consecutive blocked messages collapse into "{count} blocked messages" (`BlockedMessageGroups.tsx`) | done | `widgets/message_list.rs` (Daily use 22b, 37b); screenshot `message_list_blocked_group`; the revealed messages on the group's shaded background with the content's 0.5 rem padding (`blocked_group::shade`, #601) |
| Blocked effects | Advanced "Hide messages from blocked users" | done | Advanced → Chat (Settings 20): `selectors::message_list` drops those messages, keeping the one jumped to; `settings.toml` `advanced-hide-blocked-messages` |
| DM welcome | "Send friend request", "Accept" (confirm) + "Ignore", "Cancel friend request", "Remove friend" (confirm); "{n} mutual communities" (`DMWelcomeSection.tsx:130-205`) | done | `dms/welcome.rs` (Daily use 33, #383) |
| Leave group | "Leave group" confirm with "Leave silently"; `DELETE /channels/{id}?silent=true`; toast "Left group" (`LeaveConfirmModal.tsx`) | done | `modals/leave.rs` (Daily use 33); screenshot `leave_group_confirm` |
| Leave group | "Delete my messages" switch | later (10) | Server administration spec §16: needs its identity check |

## Invites and guild membership (spec §3.6)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Invite links | Recognition of the instance's invite bases, ≤ 10 codes per message, `<…>` skipped (`CodeLinkUtils.ts:17-61`) | done | `flaxative-core/src/invites.rs` (Daily use 16a) |
| Invite card | Guild: name, "{n} online", "{n} members", "Join community" / "Go to community" / "Invites disabled"; group DM: "Join group" / "Already joined"; "Unknown invite"; loading skeleton (`InviteEmbed.tsx`) | done | `widgets/message_content/invite.rs` (Daily use 34a); screenshots `invite_card_guild`, `invite_card_unknown`. The guild's icon and the group inviter's avatar once loaded; a guild's embed splash across the top (its aspect ratio clamped to 16:9–32:9, sized at the card's full 22.5 rem width; 3.75 rem without a size); a right press opens the message menu with "Copy community ID" and "Copy channel ID" after it (`message_actions::menu::InviteIds`, toast "Copied to clipboard"; tests `card_menu_copies_the_ids`, `card_draws_the_embed_splash`). Not drawn: the guild badge, "Report community" (no community report in the client) (#632) |
| Invite card | "Preview" for communities with visits | later (20) | no guild preview: the card joins instead (spec §13, §17 Q11); the parity remainder (Settings spec §4.2, #1243) |
| Accept modal | "You've been invited to join", 80 px icon, counts; group DM variant; "Join community" / "Join group DM" / "Go to community" / "Invites paused"; "Invite not found" (`InviteAcceptModal.tsx`) | done | `modals/invite_accept.rs` (Daily use 34a); screenshot `invite_accept_modal`. Behind the card the community's splash (cover, bottom centre) or, without one, the original's `i-like-food.svg` pattern (test `accept_modal_backdrop`). Partial: the dedicated error modals are the generic alert, the adults-only notice only on refusal (#632) |
| Accept flow | `GET /invites/{code}`, `POST /invites/{code}`, open the invite's channel; errors by code (`InviteCommands.tsx:110-289`) | done | `flaxative-core/src/invites.rs` (Daily use 16a), runtime (Daily use 28) |
| Add a community | Rail button "Create or join a community" (right click: "Create community", "Join community"); landing, Create and Join views (`AddGuildModal.tsx`) | done | `modals/add_guild.rs` (Daily use 34b); screenshots `add_guild_landing`, `add_guild_create` |
| Add a community | "Import Discord template" tile; link or code, the lookup, the paste fallback ("Open template document", the JSON), the preview with counts, `POST /guilds` with `template` (`LandingView.tsx`, `TemplateImportForm.tsx`, `fluxer_desktop` `OtherPlatformTemplateIpc.ts`) | done | `flaxative-core/src/template_import.rs`, `modals/add_guild.rs`, `flaxative-platform/src/template.rs` (#1533; Charles 2026-12-01, which reverses the part 2 spec's D6); screenshots `add_guild_landing`, `add_guild_template_link`, `add_guild_template_paste`, `add_guild_template_preview`, `add_guild_template_roles`, `add_guild_template_left_out`, `add_guild_template_partial`, `add_guild_template_powers`. Deviations: the preview lists every channel, role and what is left out (the original shows counts only); the paste fallback reads the clipboard instead of a text box; after creating, the client checks the new community holds what was planned and says so when it does not; the preview warns when everyone would have powerful permissions and, by default, removes them from `@everyone` (review of #1533) |
| Add a community | Icon crop step, guidelines note | done | the guidelines note under the name when the instance names its guidelines (`app_public.legal.guidelines_url`), the link opened in the browser (#604); a still picked icon goes through "Crop community icon" (round, zoom, rotate, "Skip cropping", "Save icon"), shared with the community settings' icon (#604) |
| Create invite | "Invite friends to {guildName}", friend rows "Invite" → "Sent", the link with copy, "Edit invite link" settings (Expire after, Max number of uses, Temporary membership) (`InviteModal.tsx`) | done | `modals/invite.rs` (Daily use 34b); screenshots `invite_modal`, `invite_settings`; "Copied" goes back to "Copy" after 3 s (#604) |
| Leave community | "Leave community" confirm, `DELETE /users/@me/guilds/{id}`, toast "Left community", hidden for the owner (`useLeaveGuild.tsx`) | done | `modals/leave.rs` (Daily use 33, 34b) |
| Leave community | "Delete my messages" switch | later (10) | Server administration spec §16: needs its identity check |

## Quick switcher (spec §3.7)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Quick switcher | Prefixes `@`, `@@`, `#`, `!`, `*` with their headers; a channel or message URL first | done | `flaxative-core/src/switcher.rs` (Daily use 19), `screens/main/quick_switcher.rs` (Daily use 35); screenshot `quick_switcher_query` |
| Quick switcher | Empty query: "Previous channels", "Mentions", "Unread channels" with their caps | done | screenshot `quick_switcher_default`. Partial: the Unread section treats INHERIT/NULL as ALL_MESSAGES (#570) |
| Quick switcher | Ranking (exact 10, prefix 7, substring 5, every word 3, fuzzy 1, confusables), ≤ 5 per category, dedup | done | `switcher.rs` |
| Quick switcher | Keys ↑/↓, Ctrl+N/Ctrl+P, Enter, Escape; strings "No matches found", footer; layout 36 rem | done | screenshot `quick_switcher_empty` |
| Quick switcher | Settings pages, virtual guilds and the server-side member fetch for `@` | later (20) | spec §17 Q12: local members only; the parity remainder (Settings spec §4.2, #1243) |

## Keybinds (spec §3.7)

Fixed, not rebindable, except the voice keys, which follow the bindings of Settings → Keybinds
(Desktop shell 35, 36; rebinding the rest is keyboard's, 19, #1242 and #937); `keybinds.rs` (Daily use 35)
with the core's `NavAction`s (`flaxative-core/src/keynav.rs`, Daily use 20).

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Keybind | Ctrl+K: Toggle quick switcher | done | `keybinds.rs` |
| Keybind | Ctrl+Alt+↑/↓: Switch between communities | done | `keybinds.rs` |
| Keybind | Alt+↑/↓: Switch between channels | done | `keybinds.rs` |
| Keybind | Alt+Shift+↑/↓: Jump between unread channels | done | `keybinds.rs` |
| Keybind | Ctrl+Alt+Shift+↑/↓: Jump between unread channels with mentions | done | `keybinds.rs` |
| Keybind | Alt+←/→: Back / forward through channel history | done | `keybinds.rs`; from any text input (the original: from the channel's text area only). Also the mouse's back and forward buttons (`keybinds::mouse_chord`, #1500) and the client title bar's arrows (`flaxative_core::keynav::history_available` dims them where the history leads nowhere) |
| Keybind | Ctrl+Alt+→: Toggle between last community and DMs | done | `keybinds.rs` |
| Keybind | Ctrl+Tab / Ctrl+Shift+Tab: Next / previous community or DMs | done | `keybinds.rs` |
| Keybind | Ctrl+1 … Ctrl+9: DMs, then the first … eighth community | done | `keybinds.rs` |
| Keybind | Ctrl+Shift+N: Create or join a community | done | `keybinds.rs` |
| Keybind | Escape: Mark channel as read | done | `keybinds.rs` (`escape_last`): after the shell's ladder |
| Keybind | Shift+Escape: Mark community as read | done | `keybinds.rs` |
| Keybind | Ctrl+P / Ctrl+I: Toggle pins / inbox | done | `keybinds.rs`; Ctrl+I from the composer when nothing but white space is typed in it, else its italic (`allow_when_empty`, #641) |
| Keybind | Ctrl+U: Toggle the member list | done | `keybinds.rs`; from the composer too, which binds no underline key (the original's keybind takes Ctrl+U before the text area, #642) |
| Keybind | Ctrl+Shift+T: Start a group DM | done | `keybinds.rs` |
| Keybind | Ctrl+Shift+L: Copy channel link | done | `keybinds.rs`; the "Copied to clipboard" toast of `TextCopyCommands.copy` when there is a channel to copy (#638) |
| Keybind | Ctrl+,: Open settings | done | `keybinds.rs` |
| Keybind | Ctrl+F: Search messages | done | `keybinds.rs` |
| Keybind | Ctrl+Alt+Shift+V: Jump to the current call | done | `keybinds.rs` |
| Keybind | Ctrl+Shift+E: Mark the top inbox channel as read | done | `keybinds.rs` |
| Keybind | PageUp / PageDown: Scroll chat up / down | done | `keybinds.rs` (`scroll_page`); with an empty composer |
| Keybind | Shift+PageUp: Jump to the oldest unread message | done | `keybinds.rs` |
| Keybind | Tab: Focus the text area | done | `keybinds.rs` (`tab`) |
| Keybind | Ctrl+Shift+U: Upload a file | done | `keybinds.rs` |
| Keybind | Ctrl+M: Toggle saved media | done | `keybinds.rs` |
| Keybind | Shift+F10: Open the context menu of the focused item | later (19) | no keyboard focus on rows before message keyboard mode (Desktop shell spec §15); keyboard (Settings spec §4.2, #1242) |
| Keybind | Message keyboard mode (E, R, P, F, +, Alt+Enter, …) | later (19) | a chat feature: it needs keyboard focus on message rows, which no shell work provides (Desktop shell spec §15); keyboard (Settings spec §4.2, #1242) |
| Keybind | Ctrl+Shift+M / Ctrl+Shift+D: global mute / deafen | done | `keybinds.rs` from the bindings, and system-wide (Desktop shell 34, 35; `docs/parity/shell.md` rows 63, 70); from a text input too, as the original's voice keys (#907) |
| Keybind | Ctrl+Shift+B: soundboard | done | `keybinds.rs` from the bindings (Desktop shell 35; `docs/parity/shell.md` row 70) |
| Keybind | Ctrl+Shift+V: compact call view | done | `keybinds.rs` from the bindings (Desktop shell 35; `docs/parity/shell.md` row 70) |
| Keybind | Ctrl+Alt+V: voice message | done | `keybinds.rs` (`Command::SendVoiceMessage`, works while typing, listed in Settings → Keybinds; checks Attach Files too, voice messages spec §5.3, #1238). Partial: not rebindable (the fixed table, as Ctrl+Shift+U) |
| Keybind | Ctrl+Enter / Escape on an incoming call | done | `keybinds.rs` from the bindings (Desktop shell 35; `docs/parity/shell.md` row 70); Escape in the focused composer declines (#907) |
| Keybind | Ctrl+Shift+H, Ctrl+/: the shortcut list | done | `keybinds.rs`: the settings open on Keybinds (Desktop shell 36; `docs/parity/shell.md` row 82) |
| Keybind | Zoom, theme and custom-CSS keys | done | Zoom in, Zoom out, Reset zoom (Settings 11; `shell.md` row 28). Partial: the custom-CSS key goes with custom CSS, theme files and sharing (18, Settings spec §4.2, #1241) |
| Keybind | Drag-and-drop keys | later (20) | spec §17 Q13; the parity remainder (Settings spec §4.2, #1243) |

## Voice follow-ups (spec §3.8)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Moderation | `PATCH /guilds/{gid}/members/{uid}` with `{mute}`, `{deaf}`, `{channel_id, connection_id?}` (#134) | done | `fluxer-api` (Daily use 5), runtime (Daily use 28) |
| Moderation | Failure modal: "You can't do that", "They left the call", "Member not found" (`VoiceMemberModerationFailedModal.tsx`) | done | `participant_menu.rs` (Daily use 21, 36) |
| Refusals | op 12 errors reach the core (#108); "Voice channel full", timed out, connection limit, not found; permission denied aborts silently | done | `fluxer-gateway` (Daily use 6), `modals/voice_refusal.rs` (Daily use 21, 36); screenshot `voice_channel_full`; a first join refused with a modal ends without a voice panel under it, as the original aborts it (#634) |
| User limit | Two-cell badge "03" and "10" (`VoiceChannelUserCount.tsx`), hidden on hover; pre-check before joining (`VoiceChannelConnector.tsx:55-63`) | done | `voice_participants.rs` (Daily use 21, 36, #107); screenshot `voice_user_limit_badge`; also hidden while the row's menu is open or its chat is open (`hoverAffordancesActive`, #634) |
| Call view | One tile: 16:9, as large as fits, centred (`VoiceGridLayout.module.css:81-97`, #428) | done | `call/` (Daily use 36); screenshot `call_view_single` |

## Chat follow-ups (spec §3.9)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Mark as unread | `mention_count` of the cached messages after the ack, `POST /read-states/ack` with the fallback (#303) | done | `flaxative-core/src/read_state.rs` (Daily use 22a), runtime (Daily use 28); the fallback sends the automatic entries in one `POST /read-states/ack-bulk` and acks only manual ones per message (#623) |
| Group DM icon | Static formats, size limit, crop 256–1024 round, "Skip", `PATCH /channels/{id}` (#317) | done | `dms/group_settings.rs` crop (Daily use 37a), runtime (Daily use 28) |
| Attachment actions | Delete (confirm, author only, Shift skips), Favorite ("Add to saved media" modal / remove), Copy image, Forward one item; viewer labels (`MediaControls.tsx:167-375`) | done | `media_viewer.rs`, `modals/add_saved_media.rs` (Daily use 22a, 37a, #376); screenshots `media_viewer_toolbar`, `attachment_hover_toolbar` |
| Audio player | Name, `size · M:SS`, progress (←/→ ±5 %), `M:SS / M:SS`, volume, favourite, rate `[1, 1.5, 2, 0.75]`, no length cap (`InlineAudioPlayer.tsx`) | done | `message_content/audio.rs` (Daily use 25, 37a, #352, #364, #378); screenshot `audio_player_playing`. Play and pause toggle and keep the position (#576); a seek before playing sets where it starts (#577); the rate is kept per kind (audio, voice message) and saved in `[media]` (#575) |
| Audio player | Voice messages: 32 bars from `waveform`, remaining time, rates `[0.75, 1, 1.5, 2]` | done | `message_content/voice_message.rs`, `message_content/audio.rs`: the original's `decodeWaveform`, `resampleWaveform`, played bars in the brand colour, a click on a bar seeks (#635); goldens `voice_message_player`, `voice_message_failed` |
| Highlight languages | dockerfile, ini, kotlin, nix, powershell, swift, toml, tsx, typescript, zig (#293) | done | vendored `.sublime-syntax` grammars (Daily use 10); screenshot `code_block_typescript`. Partial: the first block of a language is highlighted on the UI thread (#539) |
| Composer | Disabled without SEND_MESSAGES or while timed out ("You can't send messages in this channel.") | done | `composer/` (Daily use 22b, 37b); screenshot `composer_no_permission` |
| Composer | Barriers: blocked DM (+ Unblock), timeout (+ M:SS), member and account age gates, paused messaging, system DM | done | `composer/barrier.rs` (Daily use 37b); screenshot `composer_blocked_barrier`; the thread panel and the forum composer too (#602) |
| Composer | Typing: none while editing, for `+:emoji:`, `/…`, `s/a/b`; empty text sends stop; the draft echo race (#400) | done | `flaxative-core/src/chat/composer.rs` (Daily use 22b) |

## Profiles and images (spec §3.10)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Full profile | Modal with tabs "Overview", "Mutual friends ({n})", "Mutual communities / groups / places ({n})"; voice activity, local time, member since, roles, connections, "Note" (`UserProfileModal.tsx`) | done | `screens/main/profile_modal/` (Daily use 23, 38, #216); screenshots `profile_modal_overview`, `profile_modal_mutuals`. The header's relationship button (add, remove, accept, cancel, unblock; `menus::relationship_button`) and "More" (`menus::profile_more`: View global / community profile, Start voice and video call, Copy username, Copy user ID, Remove friend, Block / Unblock; screenshot `profile_modal_more_menu`), "Open DM" for a blocked user (#629). Partial: "Report user profile" (no user report flow yet) and the avatar and banner rows of "More" (#629) |
| Profile popout | Badges, custom status, voice activity, bio with "View full profile", local time, member since, roles, connections, "Message" / "Edit profile" (`UserProfilePopout.tsx:261-420`) | done | `profile_popout.rs` (Daily use 38, #217); with `MANAGE_ROLES` the roles section shows for a member without roles, "This user has no roles in this community." (#217); screenshot `profile_popout_full`; "Edit profile" opens Settings → Profile, the profile form (`docs/parity/profile.md`).; the roles section's "Add role" opens the community's roles as checkboxes over the profile (`menus::over_profile`, "No roles yet. Add roles in Community settings > Roles" without roles), and a role the viewer may manage is removed from its pill's dot ("Remove role {name}"), in the popout and the modal (#217); screenshot `profile_popout_roles_menu`. Partial: the voice card's participants, preview and join button, the hover icons (#629) |
| Local time | `timezone_offset`, "Same time as you", "{duration} ahead of you" / "behind you" | done | `flaxative-core/src/selectors/profile.rs` (Daily use 23) |
| Triggers | Message avatar and name, reply author, mention, member row, voice participant, stream spectators; Shift+click mentions; right click opens the user menu (#218) | done | Daily use 31, 38. Partial: spectator rows (#629) |
| Popout polish | The display name's size follows its length, `clamp(1.0625rem, 30rem / length, 1.25rem)` (`UserProfilePopout.module.css:47-49`) | done | `profile_popout::name_size` (#218); resting 220 ms on a member row, a message author, a reply's author, a system message's name or a voice participant fetches the profile (`UserAction::HoverProfile`, `profiles::PROFILE_HOVER_PRELOAD`); a bio's lists are drawn (`rich_text::Block::List`) and its spoilers revealed by a click (#218). Partial (#218): no slide-in (opacity, ±10 px, 0.14 s) or skeleton shimmer; mentions do not prefetch |
| Image retry | 30 s timeout, 2 retries per cycle with jitter, cooldown `min(60 s, 2 s × 2^(n−1))`, woken by focus and network (`ImageCacheUtils.ts`) | done | `images.rs` (Daily use 9, #209) |

## Notifications (spec §3.11)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Click | Restore, show and focus the window, then open the message (`NotificationsIpc.ts:175-183`) | done | Daily use 24, 27, 28 (#54, #55); raises the main window the shell keeps (`shell::Lifecycle`), not the oldest one (#623) |
| Icon | Guild-member avatar, else user avatar, else default, PNG 128 px (`NotificationIconURL.ts`) | done | Daily use 24, 28 |
| Identity | Desktop entry / AUMID with the `desktop-entry` hint, `category: im`, `urgency: normal` | done | `flaxative-platform` (Daily use 27): Flaxative's own identity (spec §17 Q6). Partial: the Velopack shortcut's AUMID differs (#544) |
| Passive updates | `PASSIVE_UPDATES` raises `last_message_id` and passes voice states on (#196) | done | `flaxative-core` (Daily use 24), devserver "Big" (Daily use 26a) |

## Report message (spec §3.12)

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Report flow | `GET /reports/flows/message`, screens walked from `start_screen_id`: options, info screens with Next, checklists with `min_checked`, outcomes screen / submit / end / link (`ReportFlowCommands.ts`) | done | `flaxative-core/src/report.rs` (Daily use 23), `modals/report.rs` (Daily use 39); screenshots `report_root`, `report_checklist` |
| Report flow | "Check your report", "Send report", `POST /reports/flows/message/submissions` | done | screenshot `report_review` |
| Report flow | "Report sent" with "Block {name}" | done | screenshot `report_done`. Partial: the flash is a banner, no step animation (#635) |
| Report flow | Legacy `POST /reports/message` when the flow cannot be parsed | done | spec §17 Q14 |

## Member list

A community's member list as the original's guild list (member list ranges, #195; spec
`docs/superpowers/specs/2026-12-06-flaxative-member-list-ranges-design.md` §12, plan
`docs/superpowers/plans/2026-12-06-flaxative-member-list-ranges.md`). Charles's checks are
`docs/acceptance/member-list-ranges.md`. A group DM's list is not part of it and keeps its
column of 40 px rows 2 px apart (spec §1).

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Member list | Rows in 44 px slots, headers in 32 px slots, nothing between them (`ChannelMembers.module.css:57-90`, `MemberListMetrics.ts:7-9`) | done | `screens::main::member_list::layout::Metrics` (Task 6): `a_community_row_is_44_px_apart_and_a_header_32`, `pixels_match_a_walk`; goldens `member_list_slots`, `light_member_list_slots`, every community member list golden redrawn once. Flaxative's own: one line under the name; with a custom status and a game the status keeps it and a 12 px controller glyph at the row's end says "Playing <game>" (spec §5.2, D3: `one_line_under_the_name`, `hover_glyph`, golden `member_list_row_status_and_game`) |
| Member list | The list scrolls to its last row at any size: virtualised, the visible row window reported, ranges following it (`ChannelMembers.tsx`, `useMemberListSubscription.ts`) | done | `member_list::windowed::view`, `model_with`, `member_list::report_shown` (Tasks 8, 9), `MemberLists::desired` (Task 2): `the_model_is_bounded_by_the_viewport`, `the_view_draws_only_the_render_window`, `content_height_does_not_depend_on_what_is_loaded`, `the_report_reaches_the_core`; end to end `scrolling_to_the_end_loads_every_page_passed`, `a_jump_to_the_middle_loads_within_a_second`; goldens `member_list_large_top` (and Light), `member_list_large_scrolled`, `member_list_large_end`. Deviation: rows are built one screen either side of the viewport (for images), the original holds only its 256 px render window (spec §13.6, D10); no per-row offset array, offsets come from the groups (§13.7); the scroll offset is kept across channels, the original starts each list at the top (§13.5, D7) |
| Member list | Ranges: resident `[0, 99]`, 100-row pages, a buffer of half a viewport (`max(1, ceil(height × 0.5 / 44))`), at most 10, the last end 100,000 (`MemberListRangeUtils.ts`) | done | `flaxative_core::member_list::ranges::{normalize, window}` (Task 1), checked against the original's own code (`fixtures/member_list/ranges/`, `tools/member-list/range-fixtures.mjs`): `ranges_match_the_original`, `normalize_matches_the_original`, `window_is_always_valid_for_the_server`, `resident_is_always_first`; `the_buffer_is_half_a_viewport` (UI). The core clamps a report to 700 visible rows and a buffer of 256 (D13) |
| Member list | 50 ms settle before a range change is sent (`MEMBER_LIST_SUBSCRIPTION_SETTLE_MS`, `useMemberListSubscription.ts:34`) | done | `SETTLE_AFTER` (Task 2): `a_viewport_further_down_waits_50_ms_then_sends`, `a_newer_viewport_replaces_the_pending_one`, `back_to_the_desired_ranges_drops_the_pending_change` |
| Member list | Rows outside the ranges are forgotten (`MemberSidebar.ts:596-760`) | done | prune on commit and filter on apply (Task 2): `prune_on_commit`, `rows_outside_the_ranges_are_never_kept`, `held_rows_are_inside_desired` (property test); end to end, at most 400 rows held while scrolling to the end |
| Member list | Placeholder rows for rows not loaded (`MemberListSkeleton.tsx`) | done | `widgets::skeleton::member_row` (Task 7): a 32 px circle, a name and a status bar at 0.45 and 0.35 opacity; `rows_not_held_are_placeholders_and_headers_never_are`, `a_placeholder_is_not_a_target`; goldens `member_list_placeholders`, `light_member_list_placeholders`, `member_list_large_loading`, `member_list_large_boundary`. Partial: static, no shimmer, bar widths seeded by the row in the original's ranges, not its values (spec §5.4, §13.2, D6) |
| Member list | Resend when a range does not arrive: after 1 s, at most 3 times (`useMemberListSubscription.ts:175-205`, `MemberListHydration.ts`) | done | `STALL_AFTER`, `MAX_RECOVERIES`, `MemberList::{hydrated, missing}` (Task 3): `a_stalled_range_is_dropped_and_asked_again`, `three_recoveries_then_quiet`, `a_resume_mid_recovery_runs_the_refresh_only`; end to end `the_stall_scenario_recovers` (`member_list_stall`). Deviation: the missing ranges are dropped and asked for again 1 s later (`REFRESH_AFTER`), because the server answers the original's identical resend with nothing (spec §0 finding 2, §6.4, §13.1, D5) |
| Member list | List updates batched for 1 s (`MEMBER_LIST_UPDATE_BATCH_MS`, `MemberSidebar.ts:122`) | not planned | each update is applied at once, as before (spec §1, §13.3, D9) |
| Member list | The remembered skeleton before the first answer (`SkeletonLayoutMemory`) | not planned | until the first answer the list is built from the members the client has, as before (spec §1, §13.4, D9) |
| Member list | "Offline" hidden above 1,000 offline members (a server rule) | done | followed: the client draws the groups the server sends; the devserver applies the threshold (Task 5, `the_offline_group_is_hidden_above_the_threshold`); end to end `the_offline_scenario_scrolls_into_offline` (`member_list_offline`), golden `member_list_large_offline` |
| Member list | The Activity section (Flaxative's own, game icons spec §7.8) | done | draws on rows 0–99 only (`resident_players`, `resident_has`), so it does not change while scrolling (spec §5.5, D4): `the_activity_section_does_not_change_on_scroll`, `the_activity_section_ignores_rows_past_99`, `resident_players_are_those_of_rows_0_to_99`. Deviation: not in the original (§13.8) |
