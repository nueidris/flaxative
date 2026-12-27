# Fluxer Native — Text chat design (sub-project 4)

Date: 2026-11-12
Status: written by an orchestrator sub-agent under Charles's standing instruction to keep going
until the native client has parity with the original. **Not yet reviewed by Charles.** Choices
he may want to overrule are listed in §17 and raised as `question` issues; none of them blocks
the build.

Inputs: program overview, Foundation, Voice and Screen share designs, the code on
`origin/screenshare` (e4e18fb), the fork at `~/src/fluxer-soundboard` (ba98441b4, read-only;
the same commit `crates/fluxer-proto/spec/SOURCE` names) and the vendored OpenAPI document
`crates/fluxer-proto/spec/openapi.json`.

Fork paths: `app/` = `fluxer_app/src/`, `feat/` = `fluxer_app/src/features/`,
`api/` = `fluxer_api/src/api/`, `S/` = `packages/schema/src/domains/`,
`C/` = `packages/constants/src/`, `gw/` = `fluxer_gateway/src/`, `mp/` =
`fluxer_media_proxy/src/`. Line numbers are at ba98441b4; an implementer re-reads the file
before relying on a value.

## 1. Goal

A user of the native client can do everything they do in a text channel or DM of the Electron
app: write with a rich composer (mentions, channels, emoji autocomplete, Markdown shortcuts,
replies, inline edit), attach and upload files, react with Unicode and custom emoji, send GIFs,
stickers and saved media, read embeds and link previews, attachments, stickers, replies and
forwards, open threads, search messages, see and manage pins and bookmarks, and manage DMs and
group DMs — looking like the original.

Built here (the overview's row plus what the fork has that belongs to text): message content
models; attachments (send, upload, render, lightbox, audio player); embeds and unfurls; custom
and Unicode emoji rendering (Twemoji, jumbo); the expression picker (emoji, stickers, saved
media, GIFs) with frecency and favourites synced like the original; reactions; the rich
composer and its autocomplete; replies; inline edit, delete, pin; the message hover action
bar and message context menu (#129 for messages); forwarding; bookmarks and recent mentions
(inbox); threads (read, post, create, side panel); search; pins; DMs and group DMs (create,
edit, recipients, close, welcome sections); new-messages divider, jump to present, jump to
message, acking read messages (#60); code-block syntax highlighting; the "Chat settings" tab
and the chat part of "Advanced".

Not in this sub-project (built in the sub-project named): recording voice messages (playing
them is here); text-to-speech "Speak
message" (7, Kokoro); compact message display mode,
message-group spacing and the other Appearance settings (7); spellcheck (7); the
"Search with…", translator and reverse image search context-menu items with their settings
(7, §17 Q5); guild emoji/sticker management (upload, rename, delete: guild settings, 7);
reporting messages (7); the friends page and relationship management beyond what the DM
picker needs (7); keyboard-mode message navigation shortcuts (6, with global shortcuts).

## 2. Acceptance

1. In a guild text channel and a DM on `fluxer.forked.io`, send, edit (inline, Up arrow on an
   empty composer), reply (with and without mention) and delete messages from the native
   client; an Electron client sees exactly what it would see from another Electron client.
2. Mention a user, a role, `@everyone` (with its confirmation), a channel and a custom emoji
   through autocomplete; type `:smile:` and `:)`; the sent content is the wire form
   (`<@id>`, `<@&id>`, `<#id>`, `<:name:id>`, Unicode) the original sends.
3. Attach images and files by the "+" menu, drag and drop, and paste (an image from the
   clipboard; text over the length limit becomes a `.txt`); mark one as spoiler, add alt text,
   upload with progress; size and count limits refuse with the original's modals. Works on the
   fork instance (`presigned_attachment_uploads: false`, multipart) and on an instance with
   presigned uploads.
4. Messages from Electron with attachments (1–10 images in the mosaic, video, audio, files,
   spoilers, alt text, expired), embeds (rich, article, image, GIF/GIFV, YouTube, Bluesky),
   stickers, forwards, replies (incl. deleted originals) and system messages render like the
   Electron app (side-by-side screenshots), with the original's sizes.
5. Reactions: add/remove through the hover bar, the picker, the pill and the context menu;
   counts and "me" state follow other clients' reactions live (including the debounced
   `MESSAGE_REACTION_ADD_MANY`); the tooltip and the reactors modal list who reacted.
6. The expression picker (GIFs, Media, Stickers, Emojis) works with search, categories,
   frecency, favourites and skin tones; frequently used emoji and favourite GIFs are the same
   as in the Electron app for the same account (synced preferences).
7. Pins popout, pin/unpin with the original's confirm, the pin system message; search with the
   filter syntax and the results panel (jump to result, "Indexing" state); bookmarks and
   recent mentions in the inbox.
8. Threads: see the thread chip, open a thread in the side panel, post in it, create a thread
   from a message.
9. DMs: open a DM from a profile, create a group DM from the friend picker, rename it, change
   its icon, add and remove people, close a DM; the DM list and header look like the original.
10. Opening a channel acks it once its newest message is visible; the new-messages divider and
    bar, "Jump to present" and jump-to-message highlight behave like the original.
11. "Chat settings" and the chat part of "Advanced" exist, persist (synced settings go to the
    server) and have parity entries.
12. `cargo xtask ci` green on both runners; everything above is exercised against the
    devserver `textchat` scenario.
13. Every channel type of §18 behaves like the original: forum and media channels list their
    posts (sort, layout, tags, search) and create posts; a post, a thread or a private thread
    opened from anywhere (sidebar, chip, system message, search result, link, forum card)
    shows its messages; announcement channels publish and follow; link channels open their
    URL behind the external-link warning; personal notes sit at the top of the DM list; each
    sidebar row has the original's icon (added 2026-11-12, §18).

## 3. What the original does

### 3.1 Protocol facts (server)

Verified in the server source; the protocol task re-verifies each against its file and adds a
fixture shaped like the server's answer (the lesson of sub-projects 2 and 3: fixtures that were
not shaped like the real server hid bugs).

**Messages** (`api/channel/controllers/MessageController.ts`, `S/message/MessageRequestSchemas.ts`):

- `POST /channels/{id}/messages` (200, the message). Body, every field optional:
  `content`, `nonce` (1–32 chars), `message_reference {message_id, channel_id, guild_id,
  type: 0 reply | 1 forward, attachment_ids ≤10, embed_indices ≤10}`, `allowed_mentions
  {parse: [users|roles|everyone], users ≤100, roles ≤100, replied_user}`, `flags` (client may
  send only SUPPRESS_EMBEDS 4 | SUPPRESS_NOTIFICATIONS 4096 | VOICE_MESSAGE 8192,
  `C/ChannelConstants.ts:116-132`), `attachments[]`, `sticker_ids` (≤3), `favorite_meme_id`,
  `tts`, `embeds` (bots). Empty messages are refused (`CannotSendEmptyMessage`). Content
  limit 2000 (4000 premium), overridable per instance by the limit `max_message_length`
  (`C/LimitConstants.ts:47-48`, `packages/limits/src/LimitDefaults.ts:84,113`).
- `PATCH /channels/{id}/messages/{id}`: `content`, `flags`, `attachments` (kept by id),
  `allowed_mentions`; non-authors can change only `flags` (suppress embeds) and
  attachments (`MessageProcessingService.ts:264-295`).
- `DELETE …/messages/{id}` (204); `POST /channels/{id}/messages/bulk-delete` exists (mods,
  not used by the client UI here).
- `POST /channels/{id}/typing` → 204, or 200 `{message_send_cooldown_ms,
  thread_create_cooldown_ms}` under slowmode.
- `POST /channels/{id}/messages/{id}/ack` body `{mention_count?, manual?}` (manual = "Mark
  as unread" ack of the previous message).
- Rate limits (`api/rate_limit_configs/ChannelRateLimitConfig.ts`): create/edit/delete 20 per
  10 s, reactions 30 per 10 s, pins 20 per 10 s, typing 20 per 10 s, search 20 per 10 s.

**Attachments** (`AttachmentUploadService.ts`, `S/message/AttachmentUploadSchemas.ts`,
`MessageRequestParser.ts`):

- Two upload paths, chosen by the discovery document's `features.presigned_attachment_uploads`
  (the fork instance says **false**; `fixtures/rest/well_known.json`):
  - *multipart* (default): `POST /channels/{id}/messages` as `multipart/form-data` with
    `payload_json` (the JSON body) and `files[n]`; each `attachments[i]` in the payload has
    `{id: n, filename, title?, description?, flags?}`.
  - *presigned*: `POST /channels/{id}/attachments` `{attachments:[{id, filename, file_size,
    content_type}]}` (1–10) → per item `upload_mode: "singlepart"` + `upload_url` (≤10 MiB)
    or `"multipart"` + `upload_id`, `part_size`, `parts[{part_number, upload_url}]`, plus
    `upload_filename`; `PUT` each URL (no auth header); for multipart `POST
    /channels/{id}/attachments/complete` `{uploads:[{upload_filename, upload_id}]}`; then
    send the message with `attachments:[{id, filename, upload_filename, file_size,
    content_type, title?, description?, flags?}]`. The original runs 4 parts at once, 4
    attempts each, 500–8000 ms backoff (`feat/messaging/upload/ChunkedAttachmentUploader.ts:12-16`).
- Limits: 10 files per message; 25 MiB per file (500 MiB premium), instance-overridable
  (`max_attachment_file_size`); upload requests 10 per 10 s; permission SEND_MESSAGES |
  ATTACH_FILES. Attachment flags: IS_SPOILER 8, CONTAINS_EXPLICIT_MEDIA 16, IS_ANIMATED 32
  (`C/ChannelConstants.ts:134-138`).
- Attachment object (`S/message/MessageResponseSchemas.ts:23-47`): `{id, filename, title,
  description, content_type, content_hash, size, url, proxy_url, width, height, placeholder
  (thumbhash, base64), flags, nsfw, duration (s), waveform (base64), expires_at, expired}`.
  `url` is signed and expires; `POST /attachments/refresh-urls {attachment_urls ≤50}`
  re-signs.

**Reactions** (`api/channel/controllers/MessageInteractionController.ts`,
`MessageReactionService.ts`):

- `PUT|DELETE /channels/{c}/messages/{m}/reactions/{emoji}/@me` (204), `DELETE
  …/{emoji}/{user_id}` (MANAGE_MESSAGES, guilds), `DELETE …/{emoji}`, `DELETE …/reactions`;
  `GET …/reactions/{emoji}/users?limit=&after=` → `{items, has_more, next_after}`.
  `{emoji}` is the URL-encoded Unicode emoji or `name:id`.
- ADD_REACTIONS is checked only for the first reactor of an emoji; external custom emoji need
  USE_EXTERNAL_EMOJIS and premium. At most 30 distinct emoji per message.
- `message.reactions`: `[{emoji:{id|null, name, animated?}, count, me?}]`.
- Gateway: `MESSAGE_REACTION_ADD|REMOVE {channel_id, message_id, emoji, user_id, session_id?,
  guild_id?, member?}`, `MESSAGE_REACTION_REMOVE_EMOJI {channel_id, message_id, emoji}`,
  `MESSAGE_REACTION_REMOVE_ALL {channel_id, message_id}`. **The native client already
  identifies with `DEBOUNCE_MESSAGE_REACTIONS`** (`fluxer_proto::gateway::IDENTIFY_FLAGS` =
  14), so reactions arrive buffered 650 ms as `MESSAGE_REACTION_ADD_MANY {channel_id,
  message_id, guild_id?, reactions:[{user_id, emoji, member?}]}`
  (`gw/session/session_dispatch_voice.erl:150-195`). No burst reactions.

**Pins**: `GET /channels/{id}/messages/pins?limit=1-50&before=<ISO timestamp>` →
`{items:[{message, pinned_at}], has_more}`; `PUT|DELETE /channels/{id}/pins/{message}` (204,
PIN_MESSAGES bit 51 in guilds; only DEFAULT and REPLY messages); `POST
/channels/{id}/pins/ack`. Pinning emits `CHANNEL_PINS_UPDATE {channel_id,
last_pin_timestamp}`, a type-6 system `MESSAGE_CREATE` and a full `MESSAGE_UPDATE`
(`pinned: true`).

**Search**: `POST /search/messages` with a JSON body (`GlobalSearchMessagesRequest`,
`MessageRequestSchemas.ts:214-305`): `hits_per_page` 1–25, `page` 1–400, `content`,
`channel_id[]`, `author_id[]`, `mentions[]`, `has[]` (`image, sound, video, file, sticker,
embed, link, poll, snapshot`), `pinned`, `min_id`/`max_id`, `link_hostname[]`,
`attachment_filename[]`, `attachment_extension[]`, `author_type[]`, their `exclude_` forms,
`sort_by` (`timestamp`|`relevance`), `sort_order`, `scope` (`current`, `open_dms`,
`all_dms`, `all_guilds`, `all`, `open_dms_and_all_guilds`), `context_channel_id`,
`context_guild_id`. Response `{messages[], channels[], total, hits_per_page, page, members?,
threads?}` or **HTTP 200** `{indexing: true}`.

**Threads** exist and are opt-in; the native client already opts in (`X-Fluxer-Features:
…,channel_threads` in `fluxer-api`, `CHANNEL_THREADS` in `IDENTIFY_FLAGS`). Types 10/11/12;
`POST /channels/{c}/messages/{m}/threads {name 1–100, auto_archive_duration?}`, `POST
/channels/{c}/threads {name, type, invitable?, auto_archive_duration?}`, thread members,
`GET /guilds/{g}/threads/active`, archived lists; permissions MANAGE_THREADS 34,
CREATE_PUBLIC_THREADS 35, CREATE_PRIVATE_THREADS 36, SEND_MESSAGES_IN_THREADS 38; events
`THREAD_CREATE|UPDATE|DELETE|LIST_SYNC|MEMBER_UPDATE|MEMBERS_UPDATE`; messages carry
`thread`; events inside threads carry `_fluxer_thread {id, parent_id, type}`. The client
treats a guild as thread-enabled only when its READY/`GUILD_CREATE` payload has a `threads`
key (`feat/threads/state/ThreadGuilds.ts:63`). Auto-archive 60/1440/4320/10080 min (default
4320) (`C/ThreadConstants.ts:116-130`).

**Expressions**: guild emoji `{id, name, animated}` and stickers `{id, name, description,
tags, animated}` arrive with the guild and in `GUILD_EMOJIS_UPDATE {guild_id, emojis}` /
`GUILD_STICKERS_UPDATE {guild_id, stickers}` (full lists). CDN: `{media}/emojis/{id}.webp?
size=N[&animated=true]`, `{media}/stickers/{id}.webp?size=160|320[&animated=true]`
(`mp/server/asset_path.rs:82-108`). Unicode emoji are Twemoji SVGs at
`{static_cdn}/emoji/{codepoints}.svg?v=2`, FE0F stripped unless the sequence has a ZWJ
(`feat/expressions/utils/EmojiUtils.ts:27-48`, `EmojiCodepointUtils.ts`).

**GIFs** go through the server (`api/gif/GifController.ts`): `GET /gifs/featured` →
`{gifs, categories:[{name, src, proxy_src, gif}]}`, `GET /gifs/trending`, `GET
/gifs/search?q=&locale=`, `GET /gifs/suggest?q=`, `POST /gifs/register-share {id, q?,
locale}`. `GifResponse {id, slug, provider, title, url, src, proxy_src, width, height,
media:{key:{src, proxy_src, width, height}}, placeholder?}`. Provider name from the discovery
document's `gif` (`{provider: "klipy", display_name: "Klipy"}` on the fork).

**Saved media ("memes")**: `GET|POST /users/@me/memes`, `PATCH|DELETE /users/@me/memes/{id}`,
`POST /channels/{c}/messages/{m}/memes {name, alt_text?, tags?, attachment_id |
embed_index}`, sent with `favorite_meme_id`; events `FAVORITE_MEME_CREATE|UPDATE|DELETE`;
50 (500 premium).

**Synced preferences**: the picker frecency, favourites, skin tone and favourite GIFs are
fields of a protobuf snapshot carried base64 in `user_settings.synced_preferences`
(READY, `USER_SETTINGS_UPDATE`) and written with `PATCH /users/@me/settings
{synced_preferences}` (`packages/schema/proto/fluxer/user/preferences/v1/*.proto`;
`preferences.proto`: `emoji_picker` 20, `sticker_picker` 21, `memes_picker` 22, `emoji` 23,
`favorite_gifs` 25, `soundboard_picker` 26, …). Other chat display settings are plain
`user_settings` fields: `inline_attachment_media`, `inline_embed_media`, `gif_auto_play`,
`render_embeds`, `render_reactions`, `render_spoilers` (`S/user/UserResponseSchemas.ts:350-358`).

**Bookmarks and mentions**: `GET|POST /users/@me/saved-messages`, `DELETE
/users/@me/saved-messages/{message_id}`, events `SAVED_MESSAGE_CREATE|DELETE`, 50 (300
premium); `GET /users/@me/mentions?limit=&before=&roles=&everyone=&guilds=`,
`RECENT_MENTION_DELETE`.

**DMs**: `POST /users/@me/channels {recipient_id}` or `{recipients[] ≤49}` (group DM; the
server may require a captcha, which `fluxer-api` already solves), `PUT|DELETE
/channels/{id}/recipients/{user}`, `PATCH /channels/{id} {name, icon}`, `DELETE
/channels/{id}` (close/leave), `PUT|DELETE /users/@me/channels/{id}/pin`; channel `nicks`;
`CHANNEL_RECIPIENT_ADD|REMOVE {channel_id, user}`. Group DM cap 50 members. Relationships
`GET /users/@me/relationships`, events `RELATIONSHIP_ADD|UPDATE|REMOVE` (the friend picker
needs them).

**Other gateway facts**: `MESSAGE_UPDATE` is always the full message (unfurls arrive this way
after create, unless SUPPRESS_EMBEDS); `MESSAGE_DELETE {channel_id, id, …}`;
`MESSAGE_DELETE_BULK {channel_id, ids}`; guild message events carry `member` without `user`.

### 3.2 Composer (`feat/channel/components/LexicalChannelTextareaContent.tsx`, `feat/lexical/composer/*`)

- A Lexical rich editor whose wire format is Markdown text; mentions, custom emoji, Unicode
  emoji and slash slots are atomic nodes (pills); Markdown syntax is highlighted live.
- Layout top to bottom: status rail (typing on the left, slowmode on the right, 1.5 rem,
  above the box), reply bar / edit bar, attachment tray, pending sticker, input row
  (`+` button, editor, GIF, Media, Stickers, Emoji, Send), character counter.
  `--footer-box-height` 3.625 rem, radius 0.75 rem, `--background-textarea`, buttons 2 rem
  with 1.375 rem Phosphor icons (`GifIcon`, `ImageSquareIcon`, `StickerIcon`, `SmileyIcon`,
  `PaperPlaneRightIcon`, `PlusIcon`), editor max height 50 svh (`app/globals.css:92-125`).
- Placeholders "Message #{channel}", "Message @{user}", "Message {group}".
- Keys: Enter sends, Shift+Enter newline (Enter inside a code fence is a newline, Ctrl+Enter
  sends); Ctrl+B `**`, Ctrl+I `*`, Ctrl+U `__`, Ctrl+Shift+S `~~` wrap the selection; Up on an
  empty composer edits the last editable message; a printable key while unfocused focuses the
  composer; Escape dismisses, in order, inline edit → pending sticker → attachments → reply.
- Autocomplete triggers (`feat/messaging/utils/SlashCommandUtils.ts:5-14`): `+:name`
  (react to the last message), `@` (`(^|\s)@(\S*)$`), `#`, `:` (≥2 chars,
  `(^|\s):([a-z0-9_+~-]{2,})$`), `/gif q`, `/sticker q`, `/saved q`, `/` commands
  (`/me`, `/shrug`, …; the list is in `SlashCommandUtils.ts`). 10 results per kind; mentions:
  members (recent speakers first when the query is empty), `@everyone`/`@here` when allowed,
  mentionable roles; `@everyone` asks for confirmation before sending. Popup max height
  30.625 rem, items 0.5 rem padding, emoji 1.5 rem.
- `:name:` typed in full and `:)`-style emoticons (128 shortcuts in `app/media/data/emojis.json`,
  setting "Turn text smileys into emoji") become emoji.
- Character counter only above 80 % of the limit ("{n} characters left", `--status-danger`
  under 50 or over); send blocked over the limit; pasting text longer than the limit makes a
  `message.txt` attachment.
- Slowmode: "Slowmode is active (mm:ss)" with a clock icon; cooldown from the typing answer.
- Typing: first `POST /typing` 1500 ms after typing starts, then at most every 8000 ms,
  at once after 16 s idle; incoming indicators expire after 10 s
  (`feat/typing/rolling/TypingSendThrottle.ts:3-8`).
- Reply bar: "Replying to **{name}**", "@ On/Off" toggle (on by default except own messages
  and DMs; Shift-click Reply turns it off), "Cancel reply".
- Inline edit: "Escape to cancel • Enter to save"; saving an empty edit asks to delete.
- Drafts per channel, saved 400 ms after the last edit.
- Plus menu: "Upload file", "Upload your message as a file", "Send voice message" (§1: later),
  "Send gift" (not on this instance), and a "Customize" submenu toggling the input buttons.
  Two presses within 500 ms open the file picker.

### 3.3 Uploads UI

`ChannelAttachmentArea`: horizontal tray, 12.5 rem square tiles (filename, size, extension
icon), drag to reorder, hover bar "Spoiler attachment"/"Remove spoiler", "Edit attachment",
"Remove attachment"; `AttachmentEditModal` (filename ≤512, alt text ≤4096, "Mark as
spoiler" → `SPOILER_` prefix + flag); `FileSizeTooLargeModal`, `TooManyAttachmentsModal`
("Whoa, this is heavy"); drop overlay `UploadDropModal` ("Upload to {name}", Shift to send
at once); progress row in the pending message (0.25 rem bar `--brand-primary-light`,
"Cancel upload"). Files are uploaded on send, not when added (the "Upload attachments before
sending" setting changes that).

### 3.4 Expression picker (`feat/expressions/components/popouts/ExpressionPickerPopout.tsx`)

Popout 592 × 690 (min 360 × 360, resizable, persisted; width snaps to 48 px), tabs "GIFs",
"Media", "Stickers", "Emojis". Emoji grid: 2.875 rem category rail, 48 px cells, ≥5 columns
(9 default), emoji 83 % of the cell, `--background-tertiary`; sections Favorites, Frequently
used (top 42), each guild's custom emoji (guild icon in the rail), then people, nature, food,
activity, travel, objects, symbols, flags (Smiley, Leaf, BowlFood, GameController, Bicycle,
Magnet, Heart, Flag icons); search "Find the emoji of your dreams"; 3 rem inspector footer;
skin tones (6). Emoji the user cannot use are hidden, with the premium upsell banner.
Frecency `score = log2(count+1) · 0.5^(age / 7 days)`, 200 keys, keys `unicode:{name}` or
`custom:{guild}:{id}` (`feat/emoji/state/UsageFrecency.ts`). Shortcuts Ctrl+E (emoji), Ctrl+G
(GIF), Ctrl+S (sticker). Shift keeps the picker open. Stickers 120 px tracks, 4 per row;
sticker sent alone, or held as a pending sticker when the composer has text. GIF picker:
masonry, columns `floor((w+8)/208)` in 2..=8, search debounce 350 ms (max 1000), suggest 250
ms, skeleton after 800 ms; views default (Favorites, Trending, categories), trending,
favourites; choosing sends the GIF's page URL as the message (auto-send on by default; Shift
inserts it instead) and `POST /gifs/register-share`.

### 3.5 Message rendering (`feat/channel/components/*`, `feat/theme/styles/Message.module.css`)

- Layout tokens (`feat/theme/styles/generated/message-layout.css`): avatar 2.5 rem, gutter
  0.75 rem, line height 1.375 rem, reply height 1.125 rem, reply font 0.875 rem, spine 0.125
  rem. Grouping: new group on author change, > 7 min gap, day change, any REPLY, system vs
  user, suppress-notifications change (`feat/messaging/utils/MessageGroupingUtils.ts:37-90`).
- Emoji: `--emoji-size-emoji` 1.5 em inline, `--emoji-size-jumbo-emoji` 3 rem when the
  message is only emoji and whitespace and has at most 30 (`JumboDetector.ts`).
- Attachments (`feat/channel/components/embeds/attachments/*`): one image fitted to 550 × 350
  (CSS max 25 rem high); 2–10 in the fixed mosaic of `MessageAttachmentUtils.ts:38-73`
  (2: 1:1 pair; 3: 2fr + 1fr with the first over two rows; 4: 2 × 2 at 3:2; 5: 2 at 3:2 over 3
  at 1:1; 6: 3 × 2; 7: 16:9 hero + 3 × 2; 8: 2 + 3 × 2; 9: 3 × 3; 10: hero + 3 × 3), 4 px gap,
  cover; thumbhash placeholder fading to the image over 0.2 s; hover toolbar (Delete,
  Download, Favorite); file card 400 px (3 rem icon box, name, size, 2.5 rem download);
  text/code files get an inline preview; audio card (36 px play, seek, rate); video poster +
  play; spoilers hide content under a `--spoiler-overlay-color` cover with a "Spoiler" pill
  (not a blur); "ALT" badge; expired overlay "This attachment has expired".
- Media proxy: `proxy_url?format=webp&width=&height=&quality=&animated=true`, width and
  height snapped to 16, 20, …, 80, 96, 128, 160, 240, 256, 300, 320, 480, 512, 600, 640,
  1024, 1280, 1536, 2048 (`C/MediaProxyImageSizes.ts`, `feat/messaging/utils/MediaProxyUtils.ts:60-190`).
- Embeds (`feat/channel/components/embeds/ChannelEmbed.tsx`, `channel_embed/RichEmbed.tsx`):
  duplicates dropped; media-only embeds render as image/GIF/GIFV/video/audio/YouTube; rich
  card with a 4 px left bar (colour or `--brand-primary-foreground`), radius 0.5 rem,
  `--background-primary`, 1 px accent border, padding 0.75/0.75/0.875 rem, max width 432 px
  with large media else 516 px; provider, author (24 px icon), title (link), description
  (Markdown only in rich and Bluesky embeds), fields (12-column grid, ≤3 inline per row),
  80 px thumbnail, media (gallery of ≤10 sharing a URL), footer (20 px icon, text, "Today
  at …"); embed media 400 × 300 (tall 400 × 450); YouTube = poster with Play and "Open in
  new tab", an iframe after Play; suppress-embeds X (author or MANAGE_MESSAGES) with its
  confirm.
- Stickers 10 rem square, contain.
- Replies (`ReplyPreview.tsx`): 2 px spine with a 0.625 rem corner from the avatar centre,
  16 px avatar, name at 64 % role colour ("@" when it pings), one-line inline Markdown,
  "Message contains attached media", "Original message was deleted", "Original message
  failed to load"; click jumps (highlight `rgb(59 130 246 / .1)` + 2 px bar, 2000 ms).
- Forwards: 4 px `--interactive-muted` bar, "↪ *Forwarded*", the snapshot's content,
  attachments and embeds.
- Mention highlight `rgb(234 197 50 / .1)` with a 2 px `rgb(234 197 50)` bar; "(edited)"
  0.625 rem with a 750 ms tooltip of the full date; system messages with icons and the
  original strings (`feat/messaging/utils/SystemMessageUtils.tsx:17-144`, joins chosen by
  `timestamp % 11`); pin system message with its two links.
- Reactions (`MessageReactions.tsx`): pills radius 0.5 rem, 1 px border, padding .125/.375
  rem, emoji 1.25 rem, count weight 600; mine `--brand-tint`/`--brand-tint-border`/
  `--text-on-brand-tint`; add-reaction button after them; tooltip after 500 ms ("{emoji}
  reacted by A, B, and N others", "Click to view all reactions"); `MessageReactionsModal`
  36.25 × 27.5 rem. Optimistic; on 429 retry with 2^n s backoff (≤3), revert on failure.
- Dividers: date divider "Weekday, Month D, YYYY"; new-messages red line with "NEW";
  `NewMessagesBar` "{n} new since {time}" + "Mark read"; "You're viewing older messages" /
  "Jump to present" pill.

### 3.6 Message actions

Hover bar (`MessageActionBar.tsx:463-690`, upstream #4876 and #4878): 3 quick reactions, a
divider, Add Reaction, Edit or Reply, Forward, More; Shift expands it (Copy message ID, Copy
message link, Mark as unread, Bookmark/Remove bookmark, Pin/Unpin, Create thread, Reply, Add
Reaction, Edit, Forward, Delete instead of More). Edit is disabled with the reason in a closed
or locked thread. Context menu (`MessageContextMenu.tsx:423-664`):
4 quick reactions, "Add reaction" submenu (16 + "Other reaction…"), "View reactions"; Edit,
Reply, Forward, Create thread; Copy message, Pin/Unpin, Bookmark/Remove bookmark, Mark as
unread, Copy message link, Speak message (§1: later), Suppress embeds; Remove reactions,
Remove all reactions, Delete message, Report message (§1: later); Copy message ID. Failed
messages: "Try again", Delete. Shift-click skips the delete/pin/unpin confirms. Confirms:
"Delete message" / "Delete this message? Can't be undone." / "Delete"; "Pin message" /
"Pin this message to the channel for everyone to see." / "Pin"; "Unpin this message?" /
"Unpin"; "Suppress embeds" with its body. Forward modal: up to 5 destinations, "Add a
comment (optional)", "Send ({n}/{limit})".

### 3.7 Search, pins, inbox, threads, DMs

- Search bar 15.25 × 2.25 rem in the header; popout sections Recent searches, Filters,
  Users, Channels, Dates; filters `from:`, `mentions:`, `has:`, `before:`, `on:`/`during:`,
  `after:`, `in:`, `pinned:`, `author-type:`, `link:`, `filename:`, `ext:`, `sort:`,
  `order:` and `-` negations (`feat/search/utils/SearchQueryParser.ts:46-79`). Results panel
  420 px, "{total} results", Sort (Newest, Oldest, Most relevant) and Scope, runs grouped by
  channel, cards with "Jump" on hover, 25 per page; "Indexing channel" state polled at 1500
  ms × 1.25 up to 5000 ms; "No results" / "Try a different search query."
- Pins popout "Pinned messages" 480 × 640 (min 320 × 200), infinite load at 80 %, empty and
  end states, Jump and unpin X ("Unpin message" / "Send this pin back in time?" / "Unpin it").
- Inbox popout with "Bookmarks" (and recent mentions) tabs (`InboxPopout.tsx`).
- Threads: chip under the parent (≤30 rem, name, count, last message), side panel 360–900 px
  (default 450), thread system messages, create pane, sidebar thread list.
- DMs: list rows 2.625 rem, 32 px avatars with status, group DMs with member count and the
  avatar cluster (#207), close X on hover, "Direct messages" header with "Create DM" +;
  header with 32 px avatar, call buttons, Pins, "Create group DM" / "Add friends to group",
  "Show members" (group); "Select friends" modal (max = cap − 1); group settings ("Group
  icon", "Group name" ≤100, "Remove icon"); welcome sections ("Say hi to **{name}**. Your DM
  starts here.", "Welcome to **{name}**. Add friends to get the group going.").

### 3.8 Settings

"Chat settings" tab (`feat/user/components/modals/tabs/ChatSettingsTab.tsx`):
Display — Media display ("When posted as links in chat" = `inline_embed_media`, "When uploaded
directly to Fluxer" = `inline_attachment_media`), Link previews ("Show embeds and preview
website links" = `render_embeds`), Reactions ("Show emoji reactions on messages" =
`render_reactions`), Spoiler content (On click / In channels I moderate / Always =
`render_spoilers`); Input — "Turn text smileys into emoji"; the Links sub-tab ("Trust all
external links", "Strip tracking parameters from URLs" = synced `sanitize_urls`); the search
engines tab (§17 Q5). Advanced → chat controls (`advanced_settings_tab/AdvancedChatControls.tsx`):
message action bar (show, only the More button, quick reactions, Shift to expand), media
buttons (GIF indicator, expiration, delete, favourite, suppress embeds), expression
autocomplete sources, input buttons (GIFs, media, stickers, emoji, send), double-click a
message to edit or reply, hide muted channels by default, keep attachments on an empty edit,
scroll to bottom on send, auto-send GIFs, save GIF favourites as saved media, upload before
sending, skip "Mark all as read" confirmation.

## 4. Architecture

```
fluxer-ui ──CoreEvent::User──▶ fluxer-core::chat ──Effect::{Api,Upload,Clipboard,Audio}──▶ apps/fluxer
   ▲   uses fluxer-emoji           uses fluxer-emoji                                   │
   │                                                                                   ▼
   └── &App ◀──────────────── CoreEvent::{Gateway,Api,Upload} ◀── fluxer-api (REST, uploads)
   └── images via ImageLoader (Twemoji SVG, emoji, stickers, attachments, embeds)
   └── files via FileSource / file dialog / clipboard (fluxer-platform, injected)
```

- **`fluxer-emoji`** (new, pure data, no I/O): the Unicode emoji dataset vendored from the
  fork's `app/media/data/emojis.json` (names, surrogates, keywords, categories, skin-tone
  variants, the 128 text shortcuts), lookups by name and by surrogate, search ranked like
  the original, `twemoji_codepoints(&str)` (FE0F rule), frecency scoring, and the jumbo rule.
  Used by `fluxer-core` (autocomplete, picker models, content conversion) and `fluxer-ui`
  (rendering, `EmojiContext` for the Markdown parser). Licence: AGPL-3.0-or-later like the
  fork's other assets the client bundles; noted in its README.
- **`fluxer-proto`**: typed message content (attachments, embeds, reactions, stickers,
  snapshots, thread object), the request/response bodies of §3.1, the new gateway events,
  guild emoji/stickers, GIFs, memes, threads, relationships, user-settings fields and a small
  **protobuf wire codec** for `synced_preferences` that edits the picker fields and keeps
  every other field byte for byte (no `prost`: prost drops unknown fields, which would erase
  the Electron app's other preferences on write).
- **`fluxer-api`**: endpoints of §3.1, the multipart message send with upload progress, the
  presigned flow (PUT without auth, parts in parallel, complete), and `refresh-urls`.
- **`fluxer-core::chat`** (new module tree): composer, uploads, reactions, expressions,
  message actions and pins, navigation and read, search, threads, DMs and chat settings. As
  images and frames, **file bytes never enter the core**: the core holds file references
  (`FileRef { id, path or clipboard handle, name, size, content_type }`) and emits
  `Effect::Upload(UploadCommand)`; the runtime reads files and streams them to
  `fluxer-api`, reporting `CoreEvent::Upload(UploadEvent::{Progress, Done, Failed})`.
- **`fluxer-platform`**: native file dialog (open, save), clipboard (text and images),
  streaming file reader for uploads, `ImageLoader` support for SVG (Twemoji) and for
  `thumbhash` placeholders, and saving a downloaded attachment.
- **`fluxer-ui`**: an inline-flow text widget that wraps text runs and inline images (emoji,
  custom emoji, mention pills) — iced's `rich_text` cannot embed images — plus every screen
  of §11. The composer stays an iced `text_editor` with a custom Markdown/mention
  highlighter (§9.1).
- **`apps/fluxer`** executes `Effect::Upload`, `Effect::Clipboard` and the new
  `ApiRequest`s, owns the file dialog and clipboard handles, and keeps upload URLs out of logs
  and `--record` output.

### 4.1 Dependencies (new)

| Crate | Use | Notes |
|---|---|---|
| `rfd` (feature `xdg-portal`, `tokio`) | Open/save file dialogs (`fluxer-platform`) | Portal on Linux (no GTK), common dialogs on Windows. Pulls `ashpd`/zbus 5, already flagged in `deny.toml` (#48); the task checks `cargo deny`. |
| `arboard` (feature `wayland-data-control`) | Clipboard images (paste screenshots, copy image) | Text could use iced's clipboard; images cannot. |
| `arborium` (a curated set of language features) | Code-block syntax highlighting | The same tree-sitter highlighter the original runs in a worker (`@arborium/*` 2.18.2 in `fluxer_app/package.json`). The task checks build time, binary size and `cargo deny`; fallback `syntect` (`default-fancy`), named in the task. |
| `thumbhash` | Attachment/embed placeholders | Tiny pure-Rust decoder; the original decodes the same format. |

No crate for emoji data (vendored JSON), protobuf (hand-written wire codec), or multipart
(`reqwest`'s `multipart` feature, already in the graph's crate, enabled by the API task). The
owning task reads each crate's current docs first.

## 5. Protocol (`fluxer-proto`, `fluxer-api`)

- `models::message`: `Attachment`, `Embed` (+ `EmbedMedia`, `EmbedAuthor`, `EmbedFooter`,
  `EmbedField`, `EmbedProvider`, `EmbedType` with `Unknown`), `Reaction`, `ReactionEmoji
  {id: Option<Snowflake>, name: String, animated: bool}` with `path_segment()` (URL-encoded
  `name` or `name:id`), `StickerItem`, `MessageSnapshot`, `MessageThread`, `MentionChannel`,
  `MessageFlags` and `AttachmentFlags` bit constants; `Message.attachments/embeds/reactions`
  become typed (unknown fields ignored, unknown enum values kept), plus `sticker_items`,
  `message_snapshots`, `thread`, `mention_channels`. Every existing fixture still parses.
- Requests: `SendMessageRequest` gains every optional field of §3.1 (`skip_serializing_if`
  so a plain send is byte-identical to today's); `AllowedMentions`; `AttachmentPayload`
  (multipart and presigned forms); `PresignedUploadRequest/Response`, `CompleteUploadsRequest`;
  `EditMessageRequest` gains `flags`, `attachments`; `PinsPage`; `ReactionUsersPage`;
  `SearchRequest` / `SearchResponse::{Results, Indexing}`; `SavedMessage`; `RecentMentionsQuery`;
  `CreateGroupDmRequest`; `EditChannelRequest {name, icon}`; `Relationship`;
  `UserSettingsPatch`; `Gif`, `GifFeatured`, `GifCategory`; `FavoriteMeme`; `GuildEmoji`,
  `GuildSticker`; `ThreadCreateRequest`; `AttachmentRefresh`.
- Gateway (typed, each with a fixture copied from the server's shape): `MESSAGE_DELETE_BULK`,
  `MESSAGE_REACTION_ADD`, `_ADD_MANY`, `_REMOVE`, `_REMOVE_ALL`, `_REMOVE_EMOJI`,
  `CHANNEL_PINS_UPDATE`, `CHANNEL_PINS_ACK`, `CHANNEL_RECIPIENT_ADD|REMOVE`,
  `GUILD_EMOJIS_UPDATE`, `GUILD_STICKERS_UPDATE`, `THREAD_CREATE|UPDATE|DELETE|LIST_SYNC|
  MEMBER_UPDATE|MEMBERS_UPDATE`, `SAVED_MESSAGE_CREATE|DELETE`, `FAVORITE_MEME_CREATE|UPDATE|
  DELETE`, `RECENT_MENTION_DELETE`, `RELATIONSHIP_ADD|UPDATE|REMOVE`; `READY` gains
  `relationships` typed and guild `emojis`, `stickers`, `threads` (key presence kept).
  `TYPED_DISPATCH_NAMES` grows accordingly.
- `prefs`: `SyncedPreferences::decode(base64) -> Result<Self, PrefsError>` holding the raw
  bytes plus parsed `emoji_picker`, `sticker_picker`, `memes_picker`, `emoji` (skin tone),
  `favorite_gifs`, `soundboard_picker` (#92), and `encode(&self) -> String` that rewrites only
  the fields that changed and copies every other top-level field unchanged. Golden test: a
  snapshot produced by the fork's own encoder (`packages/schema` TypeScript, generated by the
  task with the fork's tooling *read-only*, or written by hand from the `.proto` if that is
  not possible) decodes, and `encode(decode(x)) == x`.
- `UserSettings` accessors: `render_embeds`, `inline_attachment_media`, `inline_embed_media`,
  `render_reactions`, `render_spoilers` (`RenderSpoilers::{OnClick, IfModerator, Always}`),
  `sanitize_urls` (from prefs), `synced_preferences`.
- `limits::resolve` keys used: `max_message_length`, `max_attachment_file_size`,
  `max_attachments_per_message`, `max_reactions_per_message`, `max_bookmarks`,
  `max_favorite_memes`, `max_group_dm_recipients` with the defaults of `LimitDefaults.ts`
  when the instance does not override them.
- `fluxer-api`: `send_message_multipart(channel, &SendMessageRequest, files: Vec<UploadFile>,
  progress)`, where `UploadFile { name, content_type, size, body: UploadBody }` and
  `UploadBody` is a boxed byte stream the runtime builds from a file; `presign_attachments`,
  `put_upload(url, body)` (no token, no `X-Fluxer-*`, URL never logged), `put_upload_part`,
  `complete_uploads`; reactions, pins, search, saved, mentions, DMs/recipients, channel edit,
  relationships, user settings patch, GIFs, memes, guild emojis/stickers, threads,
  `refresh_attachment_urls`. Upload and presigned URLs are not shown to the `--record`
  observer.

## 6. Core (`fluxer-core::chat`)

### 6.1 State

```text
app.chat: Chat {
  composer: Composers           // per channel: Draft { text, mentions: Vec<MentionSpan>, reply: Option<ReplyTo>,
                                //   attachments: Vec<PendingAttachment>, sticker: Option<StickerRef>, edit: Option<EditState> }
  uploads: Uploads              // in-flight sends with files: UploadJob { nonce, channel, files, progress, state }
  expressions: Expressions      // guild emoji/stickers by guild, frecency, favourites, skin tone, memes, gif cache & favourites
  reactions: ReactionOps        // optimistic ops awaiting the server, retry counters
  pins: Pins                    // per channel: PinsPage state, popout open
  search: Search                // query, parsed filters, page, results, indexing poll
  nav: Navigation               // jump target + highlight deadline, new-messages marker per channel, at_bottom
  inbox: Inbox                  // bookmarks, recent mentions
  threads: Threads              // per guild: enabled, threads, members; open panel
  dms: Dms                      // group DM edits, picker state, relationships
  settings: ChatSettings        // local chat settings (§3.8 Advanced) + synced display settings mirror
  media: MediaPlayback          // inline audio/voice message playback state
}
```

### 6.2 Rules (each a reducer test)

- **Content conversion** (`chat::content`): the draft's mention spans become `<@id>`,
  `<@&id>`, `<#id>`, `@everyone`/`@here`; `:name:` of a custom emoji the user can use
  becomes `<:name:id>` / `<a:name:id>`; `:name:` of a Unicode emoji becomes the character
  (with the skin tone); emoticons become emoji when the setting is on and the token stands
  alone; nothing inside inline code or code fences is touched. `allowed_mentions` follows the
  reply toggle (`replied_user`) and `@everyone` only after confirmation. Length counted in
  UTF-16 code units, as the original (`String.length`).
- **Send**: blank text with no attachment, sticker or meme is not sent; over the limit is
  refused with the counter state; with attachments the send becomes an `UploadJob` (multipart
  or presigned by the discovery feature) and the pending message shows progress; failures
  keep the draft's files for "Try again". Slowmode cooldown blocks sends until it ends.
  `scroll_to_bottom_on_send` jumps to present.
- **Edit**: Up on empty composer → last own editable message (DEFAULT or REPLY, not
  pending/failed) → `EditState`; save sends `EditMessage` with the converted content; empty
  content opens the delete confirm unless the message has attachments and
  `keep_attachments_on_empty_edit`; Escape cancels.
- **Typing**: first send 1500 ms after the first edit, then ≤ every 8000 ms, at once after
  16 s idle (replaces Foundation's 8 s throttle); not while editing.
- **Autocomplete** (`chat::autocomplete`): trigger detection on the text before the cursor
  with the original's regexes and priority; result lists (≤10) built from members (recent
  authors first), roles (mentionable, by position), special mentions (permissions:
  MENTION_EVERYONE), channels (viewable, by position), emoji (fluxer-emoji search + guild
  emoji the user can use; frecency first), stickers, memes, commands. Selection replaces the
  trigger text and records a mention span.
- **Uploads**: adding a file checks count (≤ limit) and size (≤ resolved limit, premium aware)
  and reports `UploadRefusal::{TooLarge { max }, TooMany { max }}` for the modals; spoiler and
  edit change the pending item; order is the tray order; cancel aborts the job
  (`UploadCommand::Cancel`). Progress is per job (bytes sent / total).
- **Reactions**: toggling sends PUT or DELETE and applies the change at once (count ± 1, `me`);
  the server's event for the user's own session is recognised (`user_id` = me) and not
  applied twice; `ADD_MANY` applies each entry; `REMOVE_EMOJI` / `REMOVE_ALL` clear; 429 →
  retry after `retry_after` or 2^n s, ≤3, then revert; ADD_REACTIONS checked only for a new
  emoji; the 30-emoji cap refuses a new emoji. `+:name:` in the composer reacts to the last
  message.
- **Expressions**: guild emoji/stickers from READY/`GUILD_CREATE`/update events; usability
  (own guild, or another guild with USE_EXTERNAL_EMOJIS/STICKERS and premium); frecency
  recorded on send/react/pick, synced to `synced_preferences` 1.5 s after the last change
  (`ApiRequest::PatchUserSettings`); a `USER_SETTINGS_UPDATE` from another client replaces the
  picker data; GIF favourites toggled and synced; featured GIFs cached per session; search
  debounced with `Effect::Schedule` (350 ms, max 1000 ms; suggest 250/900).
- **Message actions**: delete/pin/unpin with confirm unless Shift; suppress embeds (flag 4)
  for the author or MANAGE_MESSAGES; mark unread acks the previous message with `manual:
  true` and moves the new-messages marker; copy text/link/ID emit `Effect::Clipboard`
  (link `{webapp}/channels/{guild|@me}/{channel}/{message}`); bookmark add/remove with the
  limit; forward to ≤5 destinations with an optional comment (one send per destination,
  `message_reference.type = 1`).
- **Navigation and read** (#60): `JumpToMessage { channel, message }` loads around it when not
  loaded (`around`, 50), sets the highlight for 2000 ms; the new-messages marker is the read
  state's last read id when the channel is opened; `MarkRead` is emitted when the newest
  message is visible, the window is focused and the list is at the bottom (the UI reports
  `ViewportAtBottom(channel, bool)`); "Jump to present" reloads the newest page when the
  newest is not loaded; the store keeps at most 200 messages per channel, truncating to 100
  away from the view (as the original).
- **Search**: `chat::search::parse(&str) -> SearchQuery` (the original's filter keys,
  negations, quoted values, dates → snowflake bounds in the local offset); submit sends page 1
  with `scope` default `current` (+ `context_channel_id`/`context_guild_id`); `Indexing` polls
  1500 ms × 1.25 up to 5000 ms; recent searches kept locally (10).
- **Threads**: enabled per guild by the `threads` key; THREAD_* keep the list; opening a
  thread selects it in the side panel (its own `ChannelMessages`); create from a message
  (name defaults to the message text cut to 40 chars, as the original — verify in
  `ThreadCreatePane`) or from the channel.
- **DMs**: `CreateDm { recipients }` (one → DM, several → group), recipients ≤ cap − 1;
  `CHANNEL_RECIPIENT_ADD|REMOVE` update `recipients`; close/leave deletes the channel locally
  on success; rename/icon via `PATCH /channels/{id}` (icon as data URI, static images only).
- **Settings**: synced display settings read from `user_settings` and written with `PATCH
  /users/@me/settings`; local ones in `LocalSettings::chat`; old files load.

### 6.3 Port additions

`UserAction` gains every action above (enumerated in Text chat 10's Interfaces);
`ApiRequest` / `ApiResult` the endpoints of §5; `Effect::Upload(UploadCommand::{Start(UploadJobSpec),
Cancel { nonce }})`, `Effect::Clipboard(ClipboardWrite::{Text(String), Image(MediaRef)})`,
`Effect::OpenFileDialog(FileDialog::{Attach { channel }, SaveAttachment { url, filename }})`;
`CoreEvent::Upload(UploadEvent)`, `CoreEvent::Files(FilesPicked { purpose, files: Vec<FileRef> })`
(from the dialog, a drop or a paste). `FileRef` carries no bytes. Media playback reuses
`Effect::Audio` with a new `PlaybackSource::Attachment(String)` and clip loading through the
existing `fetch_media`.

## 7. Emoji and inline images

- `fluxer-emoji` loads the dataset once (`OnceLock`), parsing an embedded JSON (~350 KB) at
  first use; the test asserts load time < 50 ms in release.
- `rich_text` builds an `EmojiContext` from `fluxer-emoji` for the fork's Markdown parser so
  `:name:` and Unicode emoji become `Node::Emoji` exactly as in the web app (today the
  context is empty and emoji stay text).
- The inline-flow widget lays out a paragraph as text runs and fixed boxes: Unicode emoji
  (Twemoji SVG via `ImageLoader`, rendered with iced `svg`), custom emoji (WebP/animated WebP),
  mention pills (text with a rounded background); 1.5 em inline (22 px at the 15 px message
  size — verify), 3 rem jumbo. Line breaking at word boundaries as cosmic-text would, with a
  cache keyed by (message, width). Text selection is not supported (it is not today either).
- Twemoji images are cached like other images. Before an image loads the emoji draws as the
  system font's glyph (cosmic-text fallback), so text never jumps in width.

## 8. Files, clipboard, drag and drop

- File dialog through `rfd` (`fluxer-platform::files::Dialogs`, injected like
  `ImageLoader`; the UI calls it only via `Task::perform`, and it returns paths, which become
  `FileRef`s). The soundboard upload dialog (Voice) switches to it (its path field stays as a
  fallback).
- Drag and drop: iced window events `FileHovered`/`FileDropped`/`FilesHoveredLeft` open the
  drop overlay; Shift held on drop sends at once. Wayland file drop support in winit is
  checked by the platform task; where absent the overlay is unreachable and the "+" menu and
  paste remain (risk §16).
- Paste: Ctrl+V (or Shift+Insert) in the composer asks the clipboard (`arboard`) for an image
  first, else lets `text_editor` paste text; text over the limit becomes `message.txt`.
- Copy: text, links and IDs through iced's clipboard; images through `arboard`.
- Save attachment: save dialog, then the runtime streams it with `download_media` (no size
  limit) into a temporary file beside the target, which takes the target's name when complete.

## 9. UI (`fluxer-ui`)

Cloned from §3.2–§3.8; each screen has a screenshot test and names the fork component and CSS
file its dimensions came from. Strings are the original's.

### 9.1 Composer (`screens/main/composer/`)

`text_editor` with: a `Highlighter` that colours Markdown syntax (as `ComposerMarkdownHighlight`)
and draws mention spans as `--text-link`-coloured `@name`/`#name` (pills are a divergence,
§15); key bindings for Enter/Shift+Enter/Ctrl+Enter in fences, Ctrl+B/I/U/Shift+S wrapping
the selection (`Edit::Paste` of the wrapped text), Up for edit, Tab/Enter/arrows for the
autocomplete, Escape ladder. The autocomplete popup sits above the composer (sections,
avatars 24 px #211, emoji 1.5 rem, sticker 2 rem). Status rail, reply bar, character counter,
slowmode, button row with tooltips, the plus menu and its Customize submenu.

### 9.2 Upload tray, drop overlay, modals (`screens/main/composer/attachments.rs`, `modals/*`)

As §3.3. A generic `widgets::modal` (backdrop, centred card, Escape) is added if the
screen-share picker's modal is not already general; the confirm modals of §3.6 reuse it.

### 9.3 Message content (`widgets/message_content/`)

Attachments (single, mosaic, file card, text preview, audio player, video poster with "Open in
browser"/play externally, spoiler cover, ALT badge, expired overlay, hover toolbar), embeds
(rich card, media-only kinds, YouTube poster with "Open in new tab", Bluesky card, suppress
X), stickers, forwarded snapshot, reply preview, thread chip, reactions row, system messages,
mention and jump highlight, "(edited)" tooltip. Media sizes are pure functions
(`fit(w, h, max_w, max_h)`, `mosaic_layout(n)`) with table tests against §3.5's numbers.

### 9.4 Lightbox (`screens/main/media_viewer.rs`)

Full-window overlay with previous/next, zoom 1–5 (double-click 2.5, step 1.25), pan, rotate,
toolbar (Close, Open in browser, Copy link, Copy image, Favorite, Download, Delete
attachment, Rotate ×2, Reset, Zoom in/out, Reply, Forward).

### 9.5 Expression picker (`screens/main/expressions/`)

The popout with four tabs (§3.4), resizable with the size persisted locally; virtualised emoji
grid (it has ~3700 cells); sticker grid; saved media grid; GIF masonry with animated WebP
previews (the `tiny` variants) playing while visible.

### 9.6 Message actions (`screens/main/message_actions/`)

Hover bar over the hovered row (Shift expands), the message context menu on
`widgets::context_menu` with the "Add reaction" submenu, confirm modals, forward modal, the
reactors modal.

### 9.7 Header popouts and panels

Search bar and its filter popout, the results panel (right side, 420 px, replaces the member
list while open), pins popout, inbox popout (Bookmarks, Mentions), the thread side panel
(resizable 360–900 px) and the sidebar thread list.

### 9.8 DMs

DM list rows with close, group avatar cluster (#207), "Create DM" +, the friend picker modal,
group settings modal, DM/group welcome sections, DM header buttons (Pins, Create group DM /
Add friends to group, Show members), the group DM member list.

### 9.9 Message list

New-messages divider and bar, "Jump to present", jump highlight, viewport-at-bottom reporting
for acks (#60), typing avatars (#211), double-click to edit or reply (setting).

### 9.10 Settings

"Chat settings" tab (Display, Input, Links) and Advanced → chat controls; parity entries.

## 10. Code highlighting

`rich_text::code_block` highlights fenced code by language (the original's alias map,
`ArboriumHighlighting.ts:17-…`; `auto` and unknown languages stay plain), capped at the
original's `MAX_CODE_HIGHLIGHT_SOURCE_LENGTH`, with the fork's inline-Markdown highlighting
for Markdown blocks (overview "Fork additions"). Colours from theme tokens for the token
classes the original styles (`feat/code_highlighting` CSS). Highlighting runs once per
message parse and is cached with the AST.

## 11. Settings parity

Entries (`docs/parity/settings.toml`, owner 4) move to `done` (or keep `planned` with a note
and a `follow-up` issue): `chat-settings-auto-send-gifs`, `-save-gif-favorites`,
`-media-buttons`, `-preupload-attachments`, `-strip-tracking`, `-trust-domains`,
`-message-action-bar`, `-expression-autocomplete`, `-input-buttons`, `-convert-emoticons`,
`-keep-attachments-on-empty-edit`, `-scroll-to-bottom-on-send`,
`-skip-mark-all-as-read-confirmation`, `-double-click-message-actions`,
`-hide-muted-channels` (stored; channel muting itself is sub-project 6/7, note it). Moved to
owner 7 with a note (§17 Q5): `chat-settings-search-engines`, `-translators`,
`-reverse-image-search`. New entries (sections without a search entry, kept by the
extractor): `section-chat_settings-display-media`, `-link-previews`, `-reactions`,
`-spoilers`, owner 4. `docs/parity/voice.md` rows "Participant menu → Mention / Message"
(`later (4)`) become `done`. A new `docs/parity/textchat.md` lists every item of §3.2–§3.7
with done / later (N) / not planned + reason.

## 12. Runtime, devserver, packaging

- `apps/fluxer`: executes the new `ApiRequest`s; `Effect::Upload` (reads files in 1 MiB
  chunks through `fluxer-platform`, multipart send with progress events at most every
  100 ms, or the presigned flow with 4 parallel parts and the original's retry/backoff);
  `Effect::Clipboard`; the dialogs; `PlaybackSource::Attachment` (fetch then play through
  `fluxer-audio`). No upload URL, presigned URL or file content reaches logs or `--record`.
- `fluxer-devserver` `textchat` scenario: a guild with custom emoji and stickers (synthetic
  WebP from `images.rs`), threads enabled, messages with every attachment/embed/sticker/forward/
  reply/system kind (fixtures shaped like the server), reactions (incl. `ADD_MANY` from a
  scripted user), pins, a group DM and relationships, saved messages and memes; REST for
  every endpoint of §5 with the server's validation (limits, permissions, empty message,
  `{indexing:true}` on the first search of a channel, then results with a tiny substring
  search over the scenario's messages); both upload paths (multipart parsing; presigned
  `PUT` to a local URL + complete; switched by a scenario flag that also sets the discovery
  feature); `GET /media/emoji/{cp}.svg` (a drawn SVG), `/media/attachments/…`,
  `/media/external/…`; GIF endpoints from a small fixture set; an unfurl `MESSAGE_UPDATE`
  1 s after a sent message with a link.
- Packaging: `rfd` uses the portal on Linux (no new library); `arboard` uses
  `wl-data-control`/X11 (no new library). Windows: nothing new.

## 13. Testing

| Layer | How |
|---|---|
| Emoji | Dataset round trip (every surrogate maps back to its name), search ranking cases from the fork's tests, Twemoji codepoints for ZWJ/FE0F/skin-tone/flag cases, frecency table, jumbo rule. |
| Protocol | A fixture per new event and endpoint, shaped like the server's (§3.1 paths cited in the fixture's README); every existing fixture still parses; `spec_contract` checks the request types against the vendored OpenAPI; prefs codec golden round trip. |
| API | wiremock: multipart body (field names, `payload_json`, file parts, progress callbacks), presigned flow (PUT without auth, parts, complete), reactions path encoding, search 200-indexing, 429 handling. |
| Core | Reducer tests for every rule of §6.2; property tests: any interleaving of optimistic reaction ops and gateway reaction events converges to the server's counts; content conversion never touches code spans and round-trips mentions. |
| UI | Headless model tests; screenshot tests for each screen of §9 against the devserver `textchat` scenario (Linux; Windows skips renderer tests per #93); media sizing table tests. |
| Whole app | Devserver end to end: send with mention + emoji, upload (both paths) with progress, react, pin, search (indexing then results), open thread, create group DM, asserted on snapshots and devserver state. |
| Live | Charles's checklist (acceptance task) against an Electron client. |

## 14. Security and privacy

- Upload and presigned URLs, attachment signed URLs and file paths are never logged nor
  recorded; `--record` replaces them with `<redacted>`.
- External links: the original's trusted-domain check and "Leaving Fluxer" warning
  (`feat/trusted_domain`) before opening an untrusted URL; "Trust all external links" skips
  it. `sanitize_urls` strips tracking parameters before sending (the original's list,
  verified by the task).
- Files are read only after the user picked, dropped or pasted them; nothing reads a path that
  came from the server.
- Server data never panics the client: malformed embeds, attachments with zero sizes, emoji
  with odd names, huge reaction counts, search results for unknown channels are tolerated.

## 15. Divergences from the original (deliberate)

- **Composer pills**: mentions and emoji are coloured text in the editor, not atomic pills
  (iced `text_editor` has no inline widgets); deleting a mention deletes it character by
  character and the span is dropped once broken. Sent content is identical.
- **No floating formatting toolbar** on selection (shortcuts only); revisit in 7.
- **Video**: ~~no in-window video playback; video attachments and embeds show the poster with
  a play button that opens the file in the system player (attachment) or browser (embed);
  GIFV embeds use the provider's animated WebP/GIF variant when present, else the poster.~~
  Superseded on 2026-11-13: videos and GIFVs play in the window (§19); the poster with
  "Open in browser" remains only as the fallback for a file that cannot be played.
- **YouTube**: poster + "Open in new tab" only (no iframe).
- **Bluesky embeds** render as the rich card with the engagement row as text.
- **No mature-media blur gate**: NSFW-flagged media uses the spoiler cover (verify the
  original's age-gate flow; listed as a parity row).
- **No sequential "Send file messages in order"** (owner 7 already).

## 16. Risks and what could not be verified

- **Inline images in text**: iced has no inline-image text layout; the inline-flow widget is
  a spike (Text chat 8). Fallback: emoji images only for jumbo messages and lines that are
  only emoji; elsewhere the system emoji font glyph (named in the task).
- **Wayland drag and drop** of files in winit 0.30 may be missing; checked in Text chat 7.
- **`arborium`** build time and binary size with many grammars are unknown; the task keeps the
  ~30 most common languages and records the cost; fallback `syntect`.
- **Synced preferences** golden data: producing a snapshot with the fork's encoder may need its
  Node toolchain; if not possible the codec is tested on hand-encoded bytes from the `.proto`
  and the live round trip is in Charles's checklist.
- **Unfurl and GIFV media** from the media proxy (whether it transcodes MP4 GIFs to animated
  WebP on request) was not verified; the GIF picker uses the `webp` media variant the server
  returns.
- **Search behaviour** on the fork instance (search backend enabled? indexing duration) was not
  checked live.
- **Screen share still in flight**: Text chat UI tasks touch `screens/main/mod.rs`,
  `header.rs`, `messages.rs` that Screen share 24–31 also touch; conflicts are mechanical and
  the integration branch is cut after screen share's UI tasks merge where possible.
- **Memory**: the emoji grid (~3700 SVG emoji) is virtualised and rasterises only visible
  cells; GIF previews are limited to visible tiles.

## 17. Questions for Charles (non-blocking; recommended choice is what gets built)

- **Q1 — Synced picker preferences.** Read and write the picker frecency, favourites, skin tone
  and favourite GIFs in `synced_preferences` (so they match the Electron app), with a
  hand-written protobuf codec that preserves every other field. Alternative: keep them local
  to the native client (no risk of clobbering other preferences; no sync).
- **Q2 — Video playback.** ~~No in-window video in this sub-project: posters open the system
  player/browser. Alternative: embed a decoder (GStreamer or ffmpeg) now, a large dependency.~~
  **Overruled by Charles on 2026-11-13:** video attachments, video embeds and GIFVs play in
  the client, inline and in the lightbox, with a bundled LGPL FFmpeg. See §19.
- **Q3 — Voice messages.** Play them here (waveform player); recording waits for sub-project 7.
  Alternative: build recording now (needs an Opus/OGG encoder dependency).
- **Q4 — Threads depth.** ~~Build reading, posting, the chip, the side panel, creating from a
  message and the sidebar list; leave forums, thread browser filters and thread settings to 7.~~
  **Overruled by Charles on 2026-11-12:** forums and every other text channel type are built
  now, and threads must actually show their content. See §18.
- **Q5 — Search engines, translators, reverse image search.** Move these three chat-settings
  items and their context-menu entries to sub-project 7. Alternative: build them now.
- **Q6 — Composer pills.** Accept coloured text instead of atomic pills (§15). Alternative: a
  custom editor widget (weeks of work, high risk).
- **Q7 — Soundboard favourites (#92).** Sync them through the same `soundboard_picker` field of
  synced preferences in this sub-project. Alternative: keep them local.

## 18. Channel types (added 2026-11-12, overrules Q4)

Charles, 2026-11-12: "We also need to support forums and all other types of text channels.
Right now they show up as 'normal' text channels and don't show anything. Also threads aren't
showing their content." This section puts every channel type of `C/ChannelConstants.ts:5-19`
in scope for this sub-project and overrules §17 Q4 (forums, the thread browser and thread
settings are no longer deferred to 7). Plan Tasks 36–48 build it. Every value below was read
in the fork at ba98441b4; the owning task re-reads the file before relying on it.

### 18.1 Why forums and threads show nothing today

Verified in the native code on `origin/textchat` (4384683) and the server:

1. **The client never subscribes to the guild's threads.** `READY`/`GUILD_CREATE` carry, per
   guild, a `threads` key that lists only the threads the user *joined*
   (`gw/guild/guild_thread_view.erl:14-50`). Every other thread (every forum post the user did
   not follow, every thread in a channel) arrives only as `THREAD_LIST_SYNC` after an op 14
   `LAZY_REQUEST` with `subscriptions: {<guild>: {threads: true, thread_member_lists: []}}`
   (`gw/guild/guild_unified_subscriptions.erl:140-165`, scope `all` when subscribed,
   `guild_thread_subscriptions.erl:256-259`). The original sends it for the selected guild
   whenever that guild is thread-enabled, and `{threads: false, thread_member_lists: []}` when a
   guild stops being one (`feat/threads/state/ThreadSubscriptions.ts:38-125`).
   `fluxer_proto::GuildSubscription` has no `threads` field, so the native client never asks;
   a forum therefore has no posts and a thread chip points at a thread the store does not know.
2. **Opening an unknown thread does nothing.** Text chat 18's `OpenThread` ignores a thread
   that is not in `Threads::by_id` (and the only way in is the gateway). A thread reached from
   a search result, a `<#id>` link, a message's `thread` object of an archived thread, or a
   forum card loaded over REST must be fetched (`GET /channels/{id}`) and then opened.
3. **Forum, media, link and category channels are treated as text.** Selecting one fetches
   `GET /channels/{id}/messages`; for a forum or media channel the server refuses messages
   (`InvalidChannelType`, `api/channel/services/message/MessageRequestService.ts:64`), a link
   channel is not text-based at all (`MessageHelpers.ts:491-494`), so the view stays empty.
   The sidebar's `ChannelKind` (`fluxer-ui/src/screens/main/model.rs:150-170`) knows only
   Text, Voice, Announcement and Dm, so forums, media, link channels and notes get `#`.
4. Thread content needs nothing new on the wire beyond (1): messages of a thread are the normal
   `GET /channels/{thread}/messages` (`api/channel/controllers/MessageController.ts:51`),
   allowed because `fluxer-api` already sends `X-Fluxer-Features: channel_threads`
   (`api/experiment/ChannelThreadsGate.ts:51-65`; without it every thread and forum route is a
   404, `BaseChannelAuthService.ts:133-138`). `_fluxer_thread` is stripped by the gateway
   (`gw/guild/guild_thread_payload.erl:139-146`): clients never see it (correcting §3.1).

### 18.2 Per type: what the original does, and what is built

Sidebar icons and click behaviour come from `getIcon()`
(`feat/channel/utils/ChannelUtils.tsx:109-189`; order: mature, then "locked" — an
`@everyone` overwrite denying VIEW_CHANNEL, or CONNECT for voice — then the plain icon) and
`feat/app/components/layout/ChannelItem.tsx:415-428`. The `*ChannelIcon` names are custom SVGs
in `feat/ui/components/icons/*.tsx` (vendored as SVG files into `theme/icons`, like the
Phosphor ones); the rest are Phosphor. Sidebar buckets (`ChannelOrganization.ts:7-11`): text
(0, 5, 998, 15, 16) before voice (2).

| Type | Sidebar icon (mature / locked / plain) | Click | View |
|---|---|---|---|
| 0 GUILD_TEXT | `MatureTextChannelIcon` / `LockedTextChannelIcon` / `TextChannelIcon` | select | messages (unchanged) |
| 2 GUILD_VOICE | `EncryptedVoiceChannelIcon` (e2ee) / `MatureVoiceChannelIcon` / `NoConnectChannelIcon` / `LockedVoiceChannelIcon` / `VoiceChannelIcon` | join (already built, Voice) | call surface + the channel's text chat (§18.2.6) |
| 4 GUILD_CATEGORY | `CaretDown` bold | toggle collapse | none |
| 5 GUILD_ANNOUNCEMENT | `Mature…` / `Locked…` / `AnnouncementChannelIcon` | select | messages + Publish/Follow (§18.2.4) |
| 10/11/12 threads | `Chats` (no lock, also for private) | open full view | thread view (§18.2.5) |
| 15 GUILD_FORUM | `LockedForumChannelIcon` / `ForumChannelIcon` (no mature variant) | select | forum view (§18.2.1) |
| 16 GUILD_MEDIA | `ImagesSquare` (no variants) | select | media view (§18.2.2) |
| 998 GUILD_LINK | `MatureLinkChannelIcon` / `LockedLinkChannelIcon` / `LinkChannelIcon` | open `channel.url` (§18.2.3) | none |
| 999 DM_PERSONAL_NOTES | `NotePencil` (fill in the DM list, bold elsewhere) | select | DM view, notes variant (§18.2.7) |

Type chip labels (`getName`, `ChannelUtils.tsx:33-82`): "Text", "Text (mature)", "Voice",
"Voice (mature)", "Category", "Link", "Link (mature)", "Announcement", "Announcement (mature)",
"Thread", "Forum", "Media", "Personal notes". Forum and media rows show unread from their posts
(`hasForumUnread`, `ChannelItem.tsx:234`).

Threads in the sidebar (`feat/threads/components/SidebarThreadList.tsx`, already Text chat 18 /
31): under each text-bucket channel, the open thread plus every joined, unarchived thread —
followed forum posts therefore appear under their forum. Rows have no icon, only the name and a
mention badge; spine tokens `--thread-spine-left` 1.5625 rem, width 0.125 rem, reach 0.375 rem,
radius 0.375 rem, `--interactive-muted`; row `padding-inline-start` 1.75 rem, name 0.875 rem.
A click opens the full view.

#### 18.2.1 Forum channels (15)

Original: `feat/forum/` (components, state, hooks, commands, utils); view
`ForumChannelView.tsx:220-259` inside `ThreadSplitView(parent)`
(`feat/channel/components/channel_view/GuildChannelView.tsx:347-351`).

- **Header**: `ChannelHeader` without the members toggle and without pins.
- **Content** (`Forum.module.css`): max width 60 rem, padding 1 rem, gap 0.75 rem; from top:
  - *Guidelines* (`channel.topic`, ≤4096; there is no `guidelines` field): collapsed by default,
    toggle `Info` 18 + "Post guidelines" + `CaretDown`/`CaretUp` 16 bold (aria "Show
    guidelines"/"Hide guidelines"), body Markdown; radius 0.5 rem, `--background-secondary`,
    toggle padding 0.625/0.75 rem.
  - *Search card* (`ForumToolbar.tsx:145-235`): `MagnifyingGlass` 18 bold, input (max 100,
    height 2.125 rem, 0.9375 rem; placeholder "Search or create a post..." when the user may
    post, else "Search posts"), clear `X` 14, "New post" (`Plus` 16 bold, only when the user
    may post). Shift+Enter opens the composer with the query as title. While searching:
    "Searching..." / "No matching posts" / "{count} matching post(s)", "Clear", and the hint
    "Shift+Enter to create a post". Card: 1 px `--background-modifier-accent` border (focus
    `--background-modifier-accent-focus`), radius 0.5 rem, `--form-surface-background`, row
    min height 3 rem. When the server's search is unavailable the input becomes a spacer.
  - *Filter row* (`ForumToolbar.tsx:237-333`): "Sort & view" pill (`SortAscending` 16 +
    `CaretDown` 12) opening a popout (min width 14 rem) with "Sort by" — "Recently active"
    (`LATEST_ACTIVITY` 0) / "Date posted" (`CREATION_TIME` 1) — and "View as" — "List"
    (`LIST` 1) / "Gallery" (`GRID` 2) (hidden for media channels); then, when the forum has
    tags, a 1 px divider, one toggle pill per tag and "Clear" (`X` 12). Tag matching follows
    `default_tag_setting` (`match_some` default, `match_all`). Sort and layout overrides are
    kept per forum for the session; defaults are `default_sort_order` and
    `default_forum_layout` (`DEFAULT` 0 = list).
  - *New-post composer* replaces the search card while open (§18.2.1 "Create").
  - *Post list* (`ForumChannelView.tsx:129-218`, `utils/ForumPostList.ts`): the pinned post
    (thread flag `PINNED` 1<<1, at most one per forum) first, then active posts, then the
    section title "Older posts" and archived posts; sort key = post id (date posted) or the
    last activity id. List: gap 0.5 rem. Gallery: `repeat(auto-fill, minmax(14rem, 1fr))`, gap
    0.75 rem. Loading: 3 skeleton cards (lines 40 %/1 rem, 80 %/0.75 rem, 25 %/0.75 rem).
    Empty: `ChatsTeardrop` 48, "There are no posts yet" / "Be the first to start a
    conversation here."; searching: "No posts match your search" / "Try different words or
    clear the tag filter."; error: "Couldn't load posts. Try again later." + "Retry"; index
    building: spinner + the search-indexing string. "Load older posts" button (no infinite
    scroll).
- **Post card** (`ForumPostCard.tsx`, `Forum.module.css` `.card`): padding 0.75 rem, gap 0.75
  rem, radius 0.5 rem, `--background-secondary` (hover `--background-modifier-hover`; the open
  post: border `--background-modifier-accent-focus`, `--background-modifier-selected`).
  Header row: `PushPinSimple` 16 fill when pinned, a "New" badge (`--status-danger`, 0.6875
  rem/700 uppercase, radius 0.25 rem), up to 3 tag pills then "+N" (pill: padding .125/.5 rem,
  radius 1 rem, `--background-secondary-alt`, 0.75 rem/600, max width 12 rem; tag emoji
  before the name). Title `post.name` 1 rem/600 `--text-secondary` (`--text-primary` when
  unread). Preview: "**{author}:** " + the first message as notification text, 2-line clamp,
  0.875 rem, or "Original message was deleted". Footer 0.8125 rem: default-reaction button with
  count (toggles that reaction on the starter; disabled when locked or archived; pill padding
  .125/.375 rem, radius 0.5 rem, `--background-tertiary`, emoji 1.25 rem, mine
  `--brand-tint`/`--brand-tint-border`), `ChatCircle` 14 fill + the message count, "{n} new
  message(s)" / "New messages", a 4 px dot and the relative time of the last activity. Gallery
  cards: a 4:3 media area with the starter's first image or video attachment (skipping
  spoiler, NSFW and expired ones; proxy fit inside 480 px), `ChatCircle` 32 when none, `Play`
  20 fill over videos. List cards: a 6 rem thumbnail on the right (`Play` 16 for video).
  Context menu: "Pin post"/"Unpin post" (MANAGE_THREADS), "Edit tags" (`ForumPostTagsModal`).
- **Loading the posts** (`feat/forum/state/ForumPosts.ts`, `hooks/useForumPosts.ts:33-48`):
  active posts are the forum's threads in the store (from `THREAD_LIST_SYNC`, §18.1);
  archived posts come from `GET /channels/{forum}/threads/search?archived=true&sort_by=
  last_message_time|creation_time&sort_order=desc&limit=25&offset=N` (+ `tag=` repeated and
  `tag_setting` when more than one tag is filtered); text search is the same endpoint with
  `name=` and `sort_by=relevance`, debounced 300 ms. HTTP **202**
  `{code: "SEARCH_INDEX_NOT_READY", message, documents_indexed, retry_after}` means "retry after
  `retry_after` s"; when search is disabled the archived list falls back to
  `GET /channels/{forum}/threads/archived/public?before=<ISO archive_timestamp>&limit=25`.
  Search answers `{threads, members, has_more, total_results, first_messages?}`
  (`S/channel/ForumRequestSchemas.ts:223-283`). Card previews of posts whose starter is not
  loaded: `POST /channels/{forum}/post-data {thread_ids ≤100}` →
  `{threads: {<id>: {owner: GuildMember|null, first_message: Message|null}}}`
  (`ForumRequestSchemas.ts:181-206`, `api/channel/controllers/ForumController.ts:69`).
  Per-post unread counts: gateway op **28** `REQUEST_FORUM_UNREADS {guild_id, channel_id,
  threads: [{thread_id, ack_message_id}] ≤40}` (4 sends per 5 s, reply timeout 15 s) answered by
  the dispatch `FORUM_UNREADS {guild_id, channel_id, threads: [{thread_id, count ≤25} |
  {thread_id, missing: true}]}` (`gw/guild/guild_request_forum_unreads.erl:8-9,207-285`,
  `feat/forum/state/ForumReadState.ts:53-190`); a count applies only while the post's ack id is
  the one sent and the user is not a member of the post.
- **Opening a post**: a click opens it in the thread side panel (route
  `/channels/{g}/{forum}/threads/{post}`, the forum list stays on the left); Shift+click opens
  the full view. The panel header for a post has only the name, "..." (`DotsThree`, "Thread
  settings") and close — no `Chats` icon, members button or "Open in full view". The starter
  message is the post's first message (**its id equals the post's id**,
  `api/channel/services/message/MessageSendService.ts:756`), rendered as a normal message
  followed by `ForumPostActions`: "React to post" (`Smiley`, opens the emoji picker on the
  starter), "Follow"/"Following" (`Bell`/`Check`; joins/leaves the thread), "Copy post link"
  (`LinkSimple`, toast "Post link copied"); gap 0.5 rem, padding .5/0/.75 rem, bottom border
  `--background-modifier-accent`. The welcome header uses the forum's icon and the post name,
  without "Started by". Messages: the normal `GET /channels/{post}/messages`.
- **Create** (`ForumPostComposer.tsx`, `commands/ForumCommands.ts:60-104`): title (placeholder
  "Give your post a title", 1.25 rem/600, max 100, Enter moves to the body, close `X` 18
  "Discard post"); body editor (placeholder "Enter a message"; Enter does not send; no slash
  commands, no typing; draft key `forum-post:{forum}`); bar: attach (`ImageSquare` 20, "Add
  images or files"), emoji (`Smiley` 20, "Add emoji"), tags ("Add tags", "Required" marker,
  "You can pick up to {count} tags." with 5, moderated tags "Only moderators can apply this
  tag."), preview toggle (`Eye`, "Preview"/"Edit", "Nothing to preview yet."), "Post".
  Errors: "Give the post a title before you send.", "Pick at least one tag for this post."
  (forum flag `REQUIRE_TAG` 1<<4), "Saved media cannot start a post. Upload the file
  instead."; slowmode "You can start another thread in {seconds} second(s)." (from
  `default_thread_rate_limit_per_user`); failure toast "Couldn't create the post: {detail}".
  "Post" is enabled with a title, no cooldown, content or an attachment, and tags when
  required. Wire: `POST /channels/{forum}/threads` `{name, auto_archive_duration:
  default_auto_archive_duration?, applied_tags?, message: {content?, flags?, attachments?,
  sticker_ids?}}` (no `nonce`, `message_reference`, `favorite_meme_id`, `tts`;
  `StartForumThreadRequest`, `ForumRequestSchemas.ts:125-149`), or multipart
  `payload_json` + `files[n]` when there are files (`:155-166`); 201 with the thread channel
  plus `message` (`:168-173`). Events: `THREAD_CREATE` with `newly_created: true`, then
  `MESSAGE_CREATE` of the starter in the post (`ThreadCreationService.ts:256-292`); if the
  starter fails the server dispatches `THREAD_DELETE`. On success the client opens the post.
  Tag rules: moderated tags need MANAGE_THREADS; `REQUIRE_TAG` without tags is refused
  (`ForumTagRules.ts:25-37`). Permission to post: SEND_MESSAGES on the forum
  (`C/ThreadPermissionUtils.ts:224`).
- **Not built**: forum channel *settings* (create/edit tags, default reaction, layout, sort,
  guidelines editing — guild channel settings are sub-project 7, as other channel settings);
  the server endpoints exist (`POST|PUT|DELETE /channels/{c}/tags[/{tag}]`, `PATCH
  /channels/{c}` with `available_tags` etc.) and `fluxer-proto` types them now so 7 only adds
  UI. Editing a post's tags (`PATCH /channels/{post} {applied_tags}`) is built.

#### 18.2.2 Media channels (16)

The forum code with these differences (`feat/forum/utils/ForumChannelUtils.ts`
`THREAD_ONLY_CHANNEL_TYPES = {15, 16}`, `isMediaChannel`): layout always gallery, no "View as"
section; the composer body placeholder is "Add a description (optional)" and an image or video
attachment is required ("Attach an image or a video to post in a media channel." — a client
rule; the server does not check it, `MessageSendService.ts:304-328`); icon `ImagesSquare`;
channel flag `HIDE_MEDIA_DOWNLOAD_OPTIONS` 1<<15 hides the download, open-in-browser and copy
buttons on images and videos in the channel and its posts (`MediaDownloadPolicy.ts`). The
server sends no `default_forum_layout` for media channels (`ThreadParentSettings.ts:218-220`).

#### 18.2.3 Link channels (998)

`channel.url` (`z.url().nullish()`, `S/channel/ChannelSchemas.ts:56`; mapper
`ChannelMappers.ts:131-138`). No messages (sending is refused), no view, no header, no composer.
A click (`LinkChannelCommands.openLinkChannel`): a URL holding an invite opens the invite
(the native client has no invite modal yet: it opens the URL like any other, §15); otherwise
`openExternalUrlWithWarning` (`feat/messaging/utils/ExternalLinkUtils.tsx:24-45`): trusted hosts
open at once, others show `ExternalLinkWarningModal` — "External link warning", "You are about
to leave {productName}", "External links can be dangerous. Be careful.", "Destination URL:",
checkbox "Always trust **{hostname}** and skip this warning next time", "Cancel" / "Visit
site". The mature-content gate of the original (`MatureContentChannelGate`) is not built (no
NSFW gate anywhere in this client, §15). The warning modal is built here and is the one every
external link uses from now on (Markdown links and embeds of Text chat 23 switch to it in
Task 43); "Trust all external links" (§3.8) skips it.

#### 18.2.4 Announcement channels (5) and announcement threads (10)

- **Publish** (crosspost): `canCrosspostMessage` (`feat/channel/components/MessageActionUtils.tsx:
  247-258`): announcement channel, DEFAULT message, sent, no snapshots, not itself a crosspost,
  SEND_MESSAGES, author or MANAGE_MESSAGES. Hover bar and menu item "Publish" (icon
  `AnnouncementChannelIcon` 16), "Published" (disabled) once the message has `CROSSPOSTED`
  (flag 1). Confirm "Publish this message?" / "Every community that follows this channel gets a
  copy. If you edit or delete it later, the copies change too." / "Publish" (Shift skips).
  Wire `POST /channels/{c}/messages/{m}/crosspost` → 200 message
  (`api/channel/controllers/MessageController.ts:498-527`). Under the user's newest
  unpublished message, `CrosspostPublishNudge`: "Not sent to followers yet." + "Publish" +
  dismiss (`XCircle` fill) + "Don't show again" (a local setting).
- **Follow**: header button "Follow" (aria "Follow channel", `ChannelHeader.tsx:873-878`) when
  the user has MANAGE_WEBHOOKS in any guild; modal "Follow this channel" with "Community" /
  "Channel" pickers ("Select a community" / "Select a channel"; targets: GUILD_TEXT channels
  where the user has MANAGE_WEBHOOKS, `C/ChannelConstants.ts:38`); wire `POST
  /channels/{src}/followers {webhook_channel_id}` → `{channel_id, webhook_id}`
  (`ChannelFollowController.ts:22-53`). The `CHANNEL_FOLLOW_ADD` (12) system message renders
  with its string (Text chat 24's table gains it). Crossposted copies (`IS_CROSSPOST`, flag 2,
  in the channels that follow) carry the author badge variant "community"
  (`UserMessage.tsx:527-531`), no reply preview, the "source deleted" string when the source is
  gone (`UserMessage.tsx:74`), and `CrosspostCommunityCard` (source guild icon, name,
  description, online count, "Go to community" / "Join community", unavailable and failed
  states) fed by `GET /channels/{c}/messages/{m}/crosspost-source`
  (`feat/channel/commands/CrosspostSourceCommands.ts`, `state/CrosspostSourceCards.ts`;
  "Join community" opens the invite like a link, §18.2.3).
- **Announcement threads** (10): a public thread created in an announcement channel is always
  type 10 (`C/ThreadConstants.ts:30-36`); no private threads there. Otherwise like 11.

#### 18.2.5 Threads (10, 11, 12) — the thread view itself

- **Opening** (`feat/threads/commands/ThreadNavigation.ts`): from a chip, the "started a
  thread" system message, the thread browser, a forum card or a search result: the side panel
  (Text chat 31). From the sidebar, Shift+click, the panel's "Open in full view"
  (`ArrowsOutSimple`), a `<#thread>` link or a jump to a message in a thread: the **full view**,
  the thread as the selected channel. A thread the store does not know is fetched first
  (`GET /channels/{id}`), then opened; a 404 (deleted, or a private thread the user cannot
  see) leaves the current view and logs it, as for any unknown channel.
- **Full-view header**: `ThreadParentCrumb` (parent icon + name, a button back to the parent,
  max width 40 %) + `CaretRight` 0.875 rem + the thread name; "Mute thread"/"Unmute thread"
  (`PATCH /channels/{t}/thread-members/@me/settings`, flags ALL_MESSAGES 2 | ONLY_MENTIONS 4 |
  NO_MESSAGES 8, exactly one, `C/ThreadConstants.ts:64-79`); "Threads" (`Chats`) opening the
  thread browser for text/announcement parents; members (`Users`, "Thread members", popout
  16.5 rem × ≤30 rem) — the member list comes from op 14 `thread_member_lists: [thread]`
  (≤10) answered by `THREAD_MEMBER_LIST_UPDATE {guild_id, thread_id, members: [{user_id,
  join_timestamp, flags, member, presence}]}` (`gw/guild/guild_thread_subscriptions.erl:
  535-578`).
- **Content**: the normal message list + composer of the thread. At the top,
  `ThreadWelcomeSection` (3.5 rem circle with `Chats` 2 rem, name 1.5 rem/600, "Started by
  {name}"; forum posts: forum icon, no "Started by"). `THREAD_STARTER_MESSAGE` (21) — the
  first message of a thread started from a message — renders the referenced parent message
  (`message_reference`) in full plus an 8 px divider; deleted: `Trash` 16 + "Original message
  was deleted." (`ThreadSystemMessages.tsx`). `THREAD_CREATED` (18) in the parent: "{user}
  started a thread {name}. See all threads" (Text chat 24 renders it; "See all threads" opens
  the browser).
- **Composer** (`ThreadComposerArea.tsx`): placeholder in the panel `Send a message in
  "{name}"`; notices "This thread is locked. Only moderators can send messages." (no composer
  unless MANAGE_THREADS) and "This thread is closed. Sending a message will open it again."
  (sending unarchives, `ThreadMessageActivity.ts:41-56`); for a non-post thread the user is not
  in: "Join this thread to follow it in your channel list and get notifications." + "Join
  thread" (`PUT /channels/{t}/thread-members/@me`; archived threads cannot be joined or left,
  `C/ThreadPermissionUtils.ts:107,176-207`).
- **Private threads (12)**: same `Chats` icon; invisible to non-members except moderators;
  created only in GUILD_TEXT parents and not from a message (create pane switch "Private
  thread" — "Only people you invite and moderators can see this thread."); thread settings
  "Allow anyone to invite" (`thread_metadata.invitable`, default true, sent only for private
  threads); leaving asks "Leave {threadName}? It's private, so you can only come back if
  someone adds you again."; "Remove from thread" (`DELETE /channels/{t}/thread-members/{user}`,
  MANAGE_THREADS or the private thread's owner). Adding people: `PUT
  /channels/{t}/thread-members/{user}` exists, but no "add to thread" UI was found in the
  original (searched `addThreadMember`, "Add to thread"); none is built.
- **Thread browser** (`ThreadBrowser.tsx`): popout with tabs "Active threads", "Archived
  threads" and, with MANAGE_THREADS in a text parent, "Archived private threads"; search
  (`GET /channels/{parent}/threads/search?name=`); sections "Joined threads" / "Other
  threads"; rows with name, message count, relative last activity; "Load more"; empty and
  failed states; "Create thread". Archived: `threads/archived/public` / `threads/archived/
  private` (MANAGE_THREADS) / `users/@me/threads/archived/private?before=<thread id>`.
- **Thread menu and settings** (`ThreadContextMenu.tsx`, `ThreadSettingsModal.tsx`): "Edit
  thread", "Close thread"/"Open thread again" (`archived`), "Lock thread"/"Unlock thread"
  (`locked`, MANAGE_THREADS), "Delete thread" (`DELETE /channels/{t}`), "Copy thread ID",
  "Leave thread"; settings: name, slowmode, auto-archive (60/1440/4320/10080), invitable —
  `PATCH /channels/{t}` (`ThreadModifyService.ts`; the task reads the request schema for the
  exact field set).

#### 18.2.6 Voice channels (2): text chat

The server allows messages in voice channels (`C/ChannelConstants.ts:23-27`). The original
shows the voice channel as the call surface (`ChannelCompactCallSurface`, expandable) above the
normal message list and composer (`GuildChannelView.tsx:446-565`). The native call view already
has a chat toggle (`screens/main/call`, `local.call.chat_open`) that shows the channel's
messages; Text chat's message list and composer replace the plain ones there through the shared
message view, and Task 43 adds a test that the chat of a voice channel is the full text-chat
view (composer, reactions, uploads). The unread count on the call surface
(`voiceTextUnreadCount`) is built there too.

#### 18.2.7 Personal notes (999)

Channel id = the user's id (`api/BrandedTypes.ts:168-170`); present in READY's private
channels when the instance policy `personal_notes_enabled` is on (filtered out otherwise,
`api/rpc/RpcService.ts:259-270`), so the client shows it exactly when the channel exists. The
DM list has it as a fixed first entry (`DirectMessageList.tsx:376-420`): `NotePencil` fill +
"Personal notes" (not sorted by activity, no close X). View: the DM view with header icon +
"Personal notes" (no call buttons, no "add friends"), welcome `PersonalNotesWelcomeSection`
("Personal notes", a 120 × 8 wavy divider, "Your private space for thoughts and reminders"),
normal composer and messages. Context menu "Purge personal notes" → confirm "Purge" → `POST
/channels/{id}/messages/purge` (only on one's own notes, `MessageController.ts:414-427`) →
toast "Purged {n} message(s) from personal notes" / "Personal notes were already empty".

#### 18.2.8 Gating

No guild feature gates forums or threads. A guild is thread-enabled exactly when its
READY/`GUILD_CREATE` entry has the `threads` key (`ThreadGuilds.ts:62-68`, already Text chat
18); for other guilds the original drops channel types 10/11/12/15/16 from its store
(`feat/channel/state/Channels.ts:155`) — the server already strips them for non-capable
sessions, and the native client follows the original (they are not listed).

### 18.3 Protocol (`fluxer-proto`, `fluxer-api`)

- `Channel` gains (all `#[serde(default)]`, lenient): `url: Option<String>` (998); `flags: u32`
  with `ChannelFlags::{PINNED = 1<<1, REQUIRE_TAG = 1<<4, HIDE_MEDIA_DOWNLOAD_OPTIONS = 1<<15}`;
  `applied_tags: Vec<Snowflake>`, `member_ids_preview: Vec<Snowflake>` (posts);
  `available_tags: Vec<ForumTag { id, name, moderated, emoji_id: Option<Snowflake>, emoji_name:
  Option<String> }>`, `default_reaction_emoji: Option<DefaultReaction { emoji_id, emoji_name }>`,
  `default_sort_order: Option<ForumSortOrder>`, `default_forum_layout: Option<ForumLayout>`,
  `default_tag_setting: Option<ForumTagSetting>`, `default_auto_archive_duration: Option<u32>`,
  `default_thread_rate_limit_per_user: Option<u32>` (forum/media; `S/channel/ThreadSchemas.ts:
  45-94`, emitted by `ThreadParentSettings.ts:180-222`). `ThreadMetadata` keeps `invitable`
  optional (`ThreadSchemas.ts:20-29`).
- Requests: `StartForumPost { name, auto_archive_duration, rate_limit_per_user, applied_tags,
  message: ForumPostMessage { content, flags, attachments, sticker_ids } }` (no `type`, no nonce)
  and `ForumPostCreated { thread: Channel (flattened), message: Option<Message> }`;
  `ThreadSearchQuery { name, tags, tag_setting, archived: Option<bool>, sort_by: ThreadSortBy::{
  LastMessageTime, ArchiveTime, Relevance, CreationTime}, sort_order: SortOrder, limit, offset }`
  → query pairs; `ThreadSearchResponse::{Results(ThreadSearchResults { threads, members,
  has_more, total_results, first_messages }), NotReady { retry_after_s: f64 }}` (202);
  `PostDataRequest { thread_ids }` / `PostData { threads: BTreeMap<Snowflake, PostDataEntry {
  owner: Option<GuildMember>, first_message: Option<Message> }> }`; `ArchivedThreadsQuery {
  before, limit }` / `ArchivedThreads { threads, members, has_more }`; `EditThreadRequest`
  (only set fields: `name`, `archived`, `locked`, `invitable`, `auto_archive_duration`,
  `rate_limit_per_user`, `applied_tags`, `flags`; the task verifies the set in
  `S/channel/ThreadRequestSchemas.ts`); `ThreadMemberSettingsPatch { flags, muted, mute_config }`
  (verify); `FollowChannelRequest { webhook_channel_id }` / `FollowedChannel { channel_id,
  webhook_id }`; `PurgeResult` (shape of `MessageController.ts:414-427`, verified by the task).
- Gateway: `GuildSubscription.{threads: Option<bool>, thread_member_lists:
  Option<Vec<Snowflake>>}`; `Opcode::RequestForumUnreads = 28` and `RequestForumUnreads {
  guild_id, channel_id, threads: Vec<ForumUnreadRequest { thread_id, ack_message_id }> }`;
  `GatewayEvent::ForumUnreads(ForumUnreads { guild_id, channel_id, threads:
  Vec<ForumUnreadEntry { thread_id, count: Option<u32>, missing: bool }> })`;
  `GatewayEvent::ThreadMemberListUpdate(ThreadMemberListUpdate { guild_id, thread_id, members:
  Vec<ThreadMemberListEntry { user_id, join_timestamp, flags, member, presence }> })`;
  `THREAD_CREATE`'s `newly_created` is read (`ThreadDispatch.ts:26-39`).
- Constants (`C/ThreadConstants.ts:94-148`): `ForumSortOrder::{LatestActivity = 0, CreationTime
  = 1}`, `ForumLayout::{Default = 0, List = 1, Grid = 2}`, `ForumTagSetting::{MatchSome,
  MatchAll}`, `ThreadMemberFlags`, limits (tags 20, applied 5, tag name 50, topic 4096, search
  limit 25 / offset 9975, post-data 100, archived list 2–100, forum-unread batch 40 and count
  cap 25).
- `fluxer-api`: `get_channel`, `create_forum_post` (JSON) and `create_forum_post_with_files`
  (multipart, the Text chat 5 machinery), `search_threads` (202 → `NotReady`), `post_data`,
  `archived_public_threads`, `archived_private_threads`, `my_archived_private_threads`,
  `edit_thread`, `delete_channel`, `add_thread_member`, `remove_thread_member`,
  `patch_thread_member_settings`, `crosspost`, `crosspost_source`, `follow_channel`,
  `purge_personal_notes`.

### 18.4 Core (`fluxer-core`)

- `chat::channel_kinds`: `view_of(&Channel) -> ChannelView::{Messages, Forum, Media, Link,
  None}` (voice is `Messages` plus the call surface the UI already draws); `messages.rs` never
  fetches messages for `Forum`, `Media`, `Link` or a category. Sidebar row model:
  `selectors::sidebar::row_icon(&App, &Channel) -> ChannelIcon` (every icon of the §18.2 table,
  with the mature/locked/e2ee rules) and `row_click(&App, &Channel) -> RowClick::{Select,
  JoinVoice, OpenLink(String), ToggleCategory}`; DM list with personal notes first.
- Thread subscription (`chat::threads` extension): op 14 `{threads: true,
  thread_member_lists: [...]}` for the selected guild when it is thread-enabled, re-sent after
  every `READY`, `{threads: false, thread_member_lists: []}` when a subscribed guild stops being
  one; thread member lists for the open thread's members popout (≤10).
- Opening anything: `OpenThread(id)` / `SelectChannel(id)` of a thread or post the store does
  not know → `ApiRequest::FetchChannel { id }` → `ApiResult::Channel(Box<Channel>)` enters
  `Threads` and the panel/full view opens; `ThreadOpenMode::{Panel, Full}`; the full view is the
  thread as `selected_channel`, whose messages load like any channel's.
- `chat::forums`: per forum `ForumState { sort, layout, tag_filter, query, archived: pages,
  search: Idle | Searching | NotReady { retry_at } | Unavailable | Failed, post_data, unread }`;
  `selectors::forum_view(&App, forum) -> ForumViewModel` (guidelines, can_post, posts: pinned,
  active, "Older posts", cards with every field of §18.2.1, empty/error/indexing states,
  load-more); `selectors::post_card(&App, post) -> PostCardModel`; create-post draft per forum
  (`ForumComposer { title, body: Draft, tags, files }`, validation errors of §18.2.1/§18.2.2,
  cooldown) sent as `ApiRequest::CreateForumPost` or as an upload job with a `ForumPost`
  target; forum unread requests via op 28 with the original's rate limit; default reaction
  toggles; follow/unfollow; pin post and edit tags.
- `chat::announcements`: `can_crosspost`, `Crosspost { confirmed }`, the nudge (newest own
  unpublished message, dismiss / "Don't show again"), `can_follow`, `FollowChannel { target }`.
- `chat::thread_admin`: browser state (tabs, search, pages), settings edit, close/reopen,
  lock/unlock, delete, join/leave (with the private-thread confirm), remove member, notification
  flags; `selectors::thread_header(&App, thread) -> ThreadHeaderModel` (crumb, mute, browser,
  members) and `thread_composer_notice(&App, thread) -> Option<ThreadNotice::{Locked, Closed,
  Join}>`; `selectors::thread_starter(&App, &Message) -> StarterModel::{Message(&Message),
  Deleted, Loading}` (fetches the referenced parent message when absent).
- `chat::links`: `OpenExternal { url }` → `Effect::OpenUrl` when trusted (host in
  `LocalSettings::chat.trusted_domains`, or "Trust all external links"), else
  `app.chat.link_warning = Some(LinkWarning { url, host })`; `ConfirmExternal { trust_host }`.
- Personal notes: `PurgeNotes { confirmed }` → `ApiRequest::PurgeNotes`; result toast.

### 18.5 UI (`fluxer-ui`)

Screens (each with model tests and screenshot tests against the devserver data of §18.6): the
sidebar icons and link click with the external-link warning modal; personal notes row, header,
welcome and purge; the forum view (guidelines, search card, filter row with the sort & view
popout, tag pills, list and gallery cards, empty/error/indexing states, "Load older posts"); the
forum post in the side panel (post header variant, `ForumPostActions`) and in full view; the
new-post composer (title, body with the Text chat composer's editor, tag picker, attach, emoji,
preview, "Post", errors); the media channel (gallery only, media required, download buttons
hidden with `HIDE_MEDIA_DOWNLOAD_OPTIONS`); announcement Publish (hover bar, menu, confirm,
nudge), Follow button and modal; the thread full view (crumb header, mute, browser, members
popout), welcome section, starter message, composer notices, thread browser, thread menu and
settings modal; voice channel chat check.

### 18.6 Devserver

The `textchat` scenario gains: a forum `#ideas` (guidelines in `topic`, 4 tags one of them
moderated, a default reaction, 30 posts: one pinned, 3 joined, 20 active, 7 archived; starters
with and without images; per-post unread counts), a media channel `#gallery` (8 posts with
image/video starters, `HIDE_MEDIA_DOWNLOAD_OPTIONS` on), an announcement channel `#releases`
where the user may publish (one published and one unpublished message of theirs), a link
channel "Docs" (`url` on an untrusted host), the user's personal notes channel with messages, a
private thread and an announcement thread, and messages in a voice channel. It answers op 14
`threads: true` with `THREAD_LIST_SYNC` of every thread of the guild, op 14
`thread_member_lists` with `THREAD_MEMBER_LIST_UPDATE`, op 28 with `FORUM_UNREADS`, and every
endpoint of §18.3 with the server's validation (tags required/moderated, 5 applied tags, media
not checked server-side, the 202 not-ready answer on the first thread search of a channel, the
starter id equal to the post id, `THREAD_CREATE` with `newly_created` then `MESSAGE_CREATE`,
crosspost sets `CROSSPOSTED`, purge only on one's own notes); thread and forum routes answer
404 without `X-Fluxer-Features: channel_threads`, like the server.

### 18.7 Divergences and risks

- No mature-content gate for link channels (no NSFW gate anywhere yet, §15) and no invite
  modal: an invite URL in a link channel opens behind the external-link warning.
- Forum/media channel settings (tags, defaults) are sub-project 7 with the rest of the guild
  channel settings; proto types exist now.
- The forum search backend may be disabled on the fork instance; the archived fallback
  (`threads/archived/public`) is built and the devserver can switch search off
  (`thread_search = false`).
- Thread member lists (`THREAD_MEMBER_LIST_UPDATE`) were read from the gateway source only; the
  live check is in the acceptance checklist.

## 19. In-client video playback (added 2026-11-13, overrules Q2)

Charles, 2026-11-13: play video attachments, video embeds and GIFV embeds inside the client,
inline and in the lightbox, like the original, with FFmpeg bundled under the LGPL. Plan:
Tasks 63–68 ("In-client video playback").

### 19.1 What the original does (fork paths under `fluxer_app/src/features/`)

- **Player** (`voice/components/media_player/components/VideoPlayer.tsx`, hooks in
  `…/media_player/hooks/`): poster with a centre "Play video" button; once started, a control
  bar with the progress bar on top (seek by click/drag, hover time), play/pause, a vertical
  volume control (mute button + slider), time display, playback rate (1, 1.5, 2, 0.75:
  `utils/MediaConstants.ts`), picture-in-picture and fullscreen. Controls hide while playing
  after idle (`MediaControlsVisibilityStateMachine.ts`). Keyboard (`useMediaKeyboard.ts`):
  Space/K play-pause, J/L ∓10 s, ←/→ ∓5 s, ↑/↓ volume ±0.1, M mute, F fullscreen, 0–9 seek to
  0–90 %, Home/End. Volume and mute are one global pair kept in local storage
  (`fluxer:media_player:volume`, `…:muted`), applied through `mediaGainFromVolumeSetting`
  (`useMediaVolume.ts`). A video plays while the window is hidden only in picture-in-picture
  (`useHiddenPlaybackGuard.ts`); several videos may play at once.
- **Inline**: attachments (`isMediaAttachment`) and video embeds (`embeds/media/EmbedVideo.tsx`)
  never autoplay; the lightbox (`messaging/components/modals/MediaViewerModal.tsx`) autoplays
  and continues from the inline position (`initialTime`).
- **GIFV** (`embeds/media/EmbedGifv.tsx`, `GifViewportGate.ts`, `app/hooks/useShouldAnimate.ts`,
  `app/hooks/useAnimatedMediaPlayback.ts`): a `<video>` muted, looping, `playsInline`,
  `preload="none"`, no controls; it loads near the viewport and plays only when in the viewport,
  the GIF autoplay setting is on (else on hover/focus), the window is focused and no lightbox is
  open; click opens the lightbox.
- **URLs and transport**: the player uses the media proxy URL the message carries (attachment
  `proxy_url`, embed `video.proxy_url`) — the client never builds one. The proxy answers byte
  ranges for stored and external media (`fluxer_media_proxy/src/server/stored/mod.rs:65`,
  `server/external/mod.rs:213`), which is how browsers seek; it does not transcode video.

### 19.2 Architecture

```
fluxer-ui ──UserAction::{PlayVideo,…,GifvView}──▶ fluxer-core::chat::video ──Effect::Media(MediaCommand)──▶ apps/fluxer media_rt
   ▲  widgets::video reads FrameBus[VideoKey::Media{id}]                                   │
   │                                                                                       ▼
   └── &App ◀── CoreEvent::Media(MediaEvent::{Opened,Position,Buffering,Ended,Failed}) ◀── fluxer-media-playback::Player
                                                                                     ├─ ByteSource = fluxer-platform HttpRangeSource (HTTP ranges)
                                                                                     ├─ VideoOut → FrameBus (I420)
                                                                                     └─ AudioOut → fluxer-audio MediaAudio (mixer source)
```

- **`fluxer-media-playback`** (new; the only crate that links FFmpeg): demux through a custom
  `AVIOContext` over a `ByteSource` (no FFmpeg protocol is compiled in), decode, convert,
  A/V-sync and seek; one demux thread and one video thread per player, at most 8 players.
  Depends on `rsmpeg`, `fluxer-video`; not on `fluxer-audio`, `tokio` or `reqwest` (sound
  and bytes come in and go out through its two traits).
- **`fluxer-core`** decides which players exist, their targets, the GIFV rules, the lightbox
  hand-off and the saved volume; it holds ids, URLs it already had, positions and states and
  never sees a pixel, a sample or a byte (the crate rules of `CLAUDE.md` are unchanged).
- **`fluxer-audio`**: a media source per player in the playback mixer, with a played-samples
  clock; it never reaches the voice send or the speaking indicators.
- **`fluxer-video`**: `VideoKey::Media { id }`. **`fluxer-ui`** reuses `widgets::video`
  (Screen share 6) inside the new `widgets::video_player`; no new I/O path.
- **`fluxer-platform`**: `HttpRangeSource` (256 KiB range requests with read-ahead and a
  small block cache, the image cache's HTTP client and host rules, a capped whole-body
  fallback for servers without ranges).

### 19.3 Decoding

- Hardware decode where FFmpeg offers it and it works at open time: VAAPI then NVDEC on Linux,
  D3D11VA then NVDEC on Windows; software otherwise, and in software after a mid-stream hardware
  error. Hardware frames are copied to system memory (`av_hwframe_transfer_data`) and converted;
  zero-copy GPU import is a later optimisation.
- Output is 8-bit I420 at most 1920×1080, converted with `swscale` from the stream's colour
  matrix and range to BT.601 limited, which the video shader assumes; audio is 48 kHz stereo
  `i16` (`swresample`), through `atempo` for rates other than 1.
- Sync: audio is the master clock when present (the mixer's consumed samples minus output
  latency), else a monotonic clock; late frames are dropped; seeking is exact (keyframe, then
  decode-and-discard). Codecs: H.264, HEVC, VP8, VP9, AV1 (dav1d in software), MPEG-4 Part 2;
  AAC, Opus, Vorbis, MP3, FLAC, PCM; containers MP4/MOV, Matroska/WebM, Ogg. Anything else is
  `Unsupported` and falls back to "Open in browser".

### 19.4 FFmpeg build, licence and packaging

- **Binding: `rsmpeg`** (MIT; its sys crate `rusty_ffmpeg` is MIT and generates bindings with
  `bindgen`, already in the graph via PipeWire). Rejected: `ffmpeg-next`/`ffmpeg-sys-next`
  (WTFPL, not in `deny.toml`'s allow list and would need an exception; the crate is in
  maintenance mode), and a hand-written FFI (FFmpeg's structs change layout between major
  versions; hand-kept offsets are a memory-safety risk for little gain). `cargo deny` needs no
  new licence.
- **Build: our own minimal LGPL FFmpeg**, pinned (version, source and artefact SHA-256 in
  `tools/ffmpeg/ffmpeg.lock`), built by a manually dispatched Forgejo workflow for Linux
  (Ubuntu 22.04, the release glibc floor) and Windows (mingw-w64 cross build, MSVC import
  libraries generated), published as release assets next to the source tarballs; CI and
  release jobs only fetch and verify. Configured `--disable-everything` plus the components of
  §19.3, without `--enable-gpl`, `--enable-nonfree` or `--enable-version3` (the build fails if
  `config.h` says otherwise), shared libraries only. External libraries: dav1d (BSD-2-Clause),
  libva (MIT, system), nv-codec-headers (MIT, headers only; the CUDA driver is loaded at run
  time). Fallback for Windows if the cross build cannot link with MSVC: a pinned BtbN
  `win64-lgpl-shared` build.
- **Licence**: the client is AGPL-3.0-or-later; LGPL-2.1-or-later libraries linked dynamically
  are compatible with it. The package ships `COPYING.LGPLv2.1`, a NOTICE with the version,
  configure line and source tarball URL/SHA-256 (the source is offered from the same Forgejo
  release, which satisfies LGPL-2.1 §6), and the libraries are replaceable files.
- **Packaging**: AppImage — the libraries in `usr/lib/flaxative/`, binary `RUNPATH`
  `$ORIGIN/../lib/flaxative`, each library's `RUNPATH` `$ORIGIN`; xtask's load-time check
  covers the bundled libraries' own dependencies; `libva.so.2`/`libva-drm.so.2` become
  declared runtime dependencies (FFmpeg links libva). Windows — the package becomes a
  Velopack installer (`Setup.exe`, per-user install under `%LocalAppData%`, Start-menu shortcut,
  uninstall entry) whose install folder holds `flaxative.exe`, the DLLs next to it and
  `licenses/`, since a single portable exe cannot carry LGPL libraries as replaceable files.
  *(Revised 2026-11-13: Charles wants an installer, not a zip — auto-update spec §0 decision 3.)* Expected growth: about 12–16 MB of libraries unpacked,
  about 5–7 MB compressed per package (installer); Task 63 measures it (no cap, Charles 2026-11-13).
- libwebrtc (LiveKit) carries its own FFmpeg H.264 decoder, linked statically with local
  symbols (`nm` shows only local `ff_*` and no global `av_*`/`avcodec_*` in the current
  binary), so the shared libraries cannot interpose on it nor it on them; Task 68's runtime
  tests play a clip in the `apps/fluxer` test binary, which links both, to keep it that way.

### 19.5 Divergences and risks

- **No picture-in-picture** (no OS PiP window in iced); the PiP button is left out, so a video
  in a hidden window is held, as the original does without PiP.
- **Fullscreen** is the window's fullscreen with the player filling it, not a separate
  surface.
- **Hardware decode** is checked on Charles's desktop only (VAAPI/NVDEC); CI runs software
  decode. Frames go through system memory: 4K video costs CPU for the copy and conversion
  (downscaled to 1080p).
- **Expired signed URLs** while playing (a long pause) fail the next range request; the runtime
  refreshes once at open only, otherwise the player shows the fallback.
- **Package format change on Windows** (portable exe → Velopack Setup.exe, revised 2026-11-13)
  changes the nightly asset name a second time after the rename (Task 62); users of the portable
  exe install once with the Setup.exe (auto-update spec §5.3).
