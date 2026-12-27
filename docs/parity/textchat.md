# Text chat parity

Where the native client stands on every piece of the original client's text-chat UI (Text
chat spec §3.2–§3.8 "What the original does", built as spec §9 "UI") and on every channel type
(spec §18.2), at the end of the Text chat sub-project's UI work (Text chat plan, Task 34). The
per-setting list of the settings pages is `docs/parity/settings.toml` (its owner-4 entries);
this file is the feature-level view. `docs/parity/voice.md` and `docs/parity/screenshare.md`
are the same view of the voice and screen-share UI.

Status is one of:

- `done`: built; the last column names the native module and its screenshot test, and after
  "Partial:" what of the original is still missing, with its `follow-up` issue.
- `later (N)`: built by sub-project N of the program overview (5 = Camera, 6 = Desktop
  shell, 10 = Server administration: content and records, 13–20 = the follow-ups of User settings, Settings spec §4.2, with 20 = the parity remainder).
- `not planned`: will not be built; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) checks this table as it checks
`voice.md` and `screenshare.md`: every row has a status, a `later` names its sub-project, a
`not planned` gives a reason, and no row is left `later (4)` now that sub-project 4 has built
its UI. `crates/flaxative-ui/tests/screenshot_suite.rs` checks that every text-chat screenshot is
named here. Fork paths are under `fluxer_app/src/` (`feat/` = `features/`); native paths under
`crates/flaxative-ui/src/` unless they name another crate; screenshots are the golden images of
`crates/flaxative-ui/tests/screenshots.rs`, with a reference copy in `docs/screenshots/`.

Two gaps run through several rows: in-window video playback is Text chat 63–68 (spec §19;
the inline and lightbox player is Text chat 67, #407, its runtime Text chat 68, #408), so
until they merge a video shows its poster with Play. The chat settings, drafts and recent
searches are written to `settings.toml`'s `[chat]` table since Daily use 7 (#371).

## Composer (spec §3.2)

`feat/channel/components/LexicalChannelTextareaContent.tsx`, `feat/lexical/composer/*`; native
`screens/main/composer/` and `widgets/composer.rs`, state in `flaxative-core/src/chat/composer.rs`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Composer | Markdown wire format, live syntax highlighting | done | `composer/highlighter.rs`; screenshot `composer_reply` |
| Composer | Mentions, custom and Unicode emoji, slash slots as atomic pills | done | Partial: coloured text, not atomic pills (spec §15, §17 Q6: iced's `text_editor` has no inline widgets); the sent content is identical |
| Composer | Layout: status rail, reply / edit bar, attachment tray, pending sticker, input row (`+`, editor, GIF, Media, Stickers, Emoji, Send), character counter; tokens of `app/globals.css:92-125` | done | `composer/mod.rs`, `composer/buttons.rs`, `composer/status_rail.rs`; screenshot `composer_reply`. Partial: the pending sticker is held and sent but not drawn above the input row (#374) |
| Composer | Placeholders "Message #{channel}", "Message @{user}", "Message {group}" | done | `composer/mod.rs`; personal notes read "Message Personal notes" and a community channel without a name "Message #channel" (`selectors/composer.rs`, #451); a placeholder wider than the box stays on one line, cut with an ellipsis (`widgets/composer.rs` `with_placeholder`, #419) |
| Composer | Enter sends, Shift+Enter newline, Enter in a code fence is a newline, Ctrl+Enter sends | done | `widgets/composer.rs` |
| Composer | Ctrl+B / Ctrl+I / Ctrl+U / Ctrl+Shift+S wrap the selection | done | `widgets/composer.rs` |
| Composer | Up on an empty composer edits the last editable message | done | `composer/mod.rs`, `UserAction::EditLastMessage` |
| Composer | A printable key while unfocused focuses the composer | done | `app.rs` |
| Composer | Escape ladder: inline edit → pending sticker → attachments → reply | done | `flaxative-core/src/chat/composer.rs` |
| Composer | Floating formatting toolbar on selection | later (20) | shortcuts only (spec §15); the parity remainder (Settings spec §4.2, #1243) |
| Autocomplete | `@` members (recent speakers first), `@everyone` / `@here` when allowed, mentionable roles; 10 per kind | done | `composer/autocomplete.rs`, `flaxative-core/src/chat/autocomplete.rs`; screenshot `composer_autocomplete_mentions`. Recent speakers lead only an empty query; a typed one ranks by match (#347) |
| Autocomplete | `#` channels, `:` emoji (≥2 chars), `+:name` reaction | done | screenshot `composer_autocomplete_emoji` |
| Autocomplete | `/gif`, `/sticker`, `/saved` and `/` commands (`/me`, `/shrug`, … of `SlashCommandUtils.ts`) | done | `flaxative-core/src/chat/autocomplete.rs` |
| Autocomplete | `@everyone` asks for confirmation before sending | done | `composer/mod.rs` (`EveryoneConfirm`); a Shift-drop send asks it too (#355) |
| Composer | A message, edit, forum post or forward (its comment and, unless only media goes, the message's text) with what looks like a session, bot or OAuth2 token asks before it is sent, ahead of the `@everyone` confirm; personal notes are exempt | done | `flaxative-core/src/chat/auth_tokens.rs`, `message_actions/confirm.rs`; fluxerapp/fluxer#4879, patterns as in `AuthTokenPatterns.ts`. The warning's wording is ours. Post titles and `message.txt` are checked too; files from the disk, filenames and alt text are not |
| Composer | `:name:` typed in full and `:)`-style emoticons become emoji ("Turn text smileys into emoji") | done | `flaxative-core/src/chat/composer.rs`, `chat/content.rs`; no emoticon inside a Markdown link is converted (`findMarkdownLinkEnd`, #347) |
| Composer | Character counter above 80 %, `--status-danger` under 50 or over; send blocked over the limit | done | `composer/mod.rs`; screenshot `composer_counter` |
| Composer | Pasting text longer than the limit makes `message.txt` | done | `composer/mod.rs`. Partial: the whole draft is filed, not the pasted text (#335) |
| Composer | Slowmode "Slowmode is active (mm:ss)" with the clock icon | done | `composer/status_rail.rs`; the countdown also starts from the typing answer's cooldown (#307) |
| Composer | Typing: first send after 1500 ms, then every 8000 ms, at once after 16 s idle; indicators expire after 10 s; avatars in the typing bar | done | `flaxative-core/src/typing.rs`, `composer/status_rail.rs` (#211) |
| Reply bar | "Replying to **{name}**", "@ On/Off" (on by default except own messages, DMs and authors who prefer no mention; Shift-click Reply turns it off), "Cancel reply" | done | `composer/reply_bar.rs`; screenshot `composer_reply`; "Override mention preference?" before the switch goes against an author's preference, unless they chose no warning (`message_actions/confirm.rs`). Unlike the original, Shift-click Reply counts for an author with a preference too, and asks the same |
| Inline edit | "Escape to cancel • Enter to save"; saving an empty edit asks to delete | done | `composer/edit.rs`; screenshot `composer_edit_inline` |
| Composer | Drafts per channel, saved 400 ms after the last edit | done | `flaxative-core/src/chat/composer.rs`. Kept across restarts in `[chat.drafts]` (Daily use 7); the draft echo race is fixed (Daily use 22b, #400); text typed in the composer during an inline edit is the draft's (`UserAction::DraftEdited`), and a key typed while no box is focused goes into the edit box (#400) |
| Plus menu | "Upload file", "Upload your message as a file", "Customize" submenu; two presses within 500 ms open the file picker | done | `composer/plus_menu.rs` |
| Plus menu | "Send voice message" | done | `composer/plus_menu.rs`, `screens/main/voice_note.rs`: after "Upload your message as a file", greyed with "You can't send messages in this channel." / "You can't upload files in this channel.", else "Ctrl+Alt+V" under it; not in a draft; opens the "Voice message" modal (record, Stop, trim with the handles and the playhead, Play/Pause, Re-record, Send; voice messages spec §5.2, §5.3, #1238); goldens `plus_menu_voice_message*`, `voice_message_modal_*` |
| Plus menu | "Create poll" and its form: question, answers, duration, anonymous, when the results show, multiple answers | done | `composer/plus_menu.rs`, `modals/poll_create.rs`, `flaxative-core/src/chat/polls.rs` (`prepare_poll`, `poll_block`) (#3). Partial: no emoji for an answer, no character counter per answer, no small-group warning, no line about moderators seeing the votes of an anonymous community poll, not offered in the thread side panel |
| Composer | The mic button: hold to record, drag up to lock, release to send | not planned | The original's mic recorder is its mobile layout's (`TextareaButtons.tsx:188-207`); Flaxative is desktop-only, so voice messages are recorded in the modal (plus menu, Ctrl+Alt+V), as in the original desktop app (Charles, 2026-12-05; voice messages spec §5.1) |
| Composer | Voice messages: a selection under 0.5 s cannot be sent; the limit `max_voice_message_duration` (fallback 1200 s) stops the modal into review (the original's modal has none); slowmode disables Send (spec §5.7) | done | `flaxative-core/src/chat/voice_note.rs`, `selectors/voice_note.rs` |
| Composer | Voice messages: the file | done | AAC-LC 48 kHz mono 96 kbit/s in `.m4a` (`audio/mp4`) on both upload paths, `duration` and `waveform` computed as the original's `buildWaveformBytes` (`flaxative-media-playback/src/encode.rs`, `flaxative-audio/src/voice_note`); the modal's file is AAC too where the original sends WAV (spec §5.5, §13). Muxer `mp4` until FFmpeg revision 3 (`ipod`, Task 14) |
| Composer | Voice messages: errors "Microphone access was denied. …", and "Something went wrong" with "Recording failed. Try again." or "Unable to send voice message. Try again." | done | `screens/main/voice_note.rs` |
| Plus menu | "Send gift" | not planned | gifts are not offered on this instance |

## Uploads (spec §3.3)

`ChannelAttachmentArea`, `AttachmentEditModal`, `UploadDropModal`; native
`screens/main/composer/attachments.rs`, `screens/main/modals/`, state in
`flaxative-core/src/chat/uploads.rs`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Uploads | Horizontal tray of 12.5 rem tiles (name, size, extension icon), drag to reorder | done | `composer/attachments.rs`; screenshot `upload_tray` |
| Uploads | An image file's tile shows its picture, cropped to fill (pasted, dropped or picked; at most 10 MiB) | done | `composer/attachments.rs` `Previews`, `LocalFiles::preview` (#782); screenshot `upload_tray_thumbnail`. Videos keep their icon (the original shows a frame), animations show their first frame |
| Uploads | Hover bar: "Spoiler attachment" / "Remove spoiler", "Edit attachment", "Remove attachment" | done | `composer/attachments.rs`; screenshot `upload_tray` |
| Uploads | `AttachmentEditModal`: filename ≤512, alt text ≤4096, "Mark as spoiler" | done | `modals/attachment_edit.rs`; screenshot `attachment_edit_modal` |
| Uploads | `FileSizeTooLargeModal`, `TooManyAttachmentsModal` ("Whoa, this is heavy") | done | `modals/upload_errors.rs`. Partial: the Plutonium upsell variant is not built (the native client sells nothing, spec §15) |
| Uploads | Drop overlay "Upload to {name}", Shift to send at once | done | `modals/drop_overlay.rs`; screenshot `upload_drop_overlay`. Partial: files of one drop split across event batches are sent as two messages (#416) |
| Uploads | Paste an image from the clipboard | done | Partial: the composer does not hand pasted images to the runtime yet (#365) |
| Uploads | Progress row in the pending message (0.25 rem bar, "Cancel upload") | done | `screens/main/messages.rs`; screenshot `upload_progress`; a cancel that crosses the answer takes the sent files back out of the tray (#336) |
| Uploads | Upload on send; "Upload attachments before sending" uploads when added | done | `flaxative-core/src/chat/uploads.rs` |

## Expression picker (spec §3.4)

`feat/expressions/components/popouts/ExpressionPickerPopout.tsx`; native
`screens/main/expressions/`, state in `flaxative-core/src/chat/expressions.rs` and `flaxative-emoji`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Picker | Popout 592 × 690, tabs "GIFs", "Media", "Stickers", "Emojis" | done | `expressions/mod.rs`; screenshot `emoji_picker`. Resizable from its top and left edges (min 360 × 360, 48 px snap), the size kept on this machine (`[chat] expression_picker_width`, `_height`); the composer's expression buttons switch its tab while it is open (#414). Partial: animated stickers and saved videos show a still or an icon; the premium banner's dismissal lasts for the session (#414) |
| Picker | Shortcuts Ctrl+E, Ctrl+G, Ctrl+S; Shift keeps the picker open | done | `expressions/mod.rs` |
| Emoji | Category rail, 48 px cells, ≥5 columns, sections Favorites, Frequently used (42), guild emoji, then the Unicode categories | done | `expressions/emoji_grid.rs`; screenshot `emoji_picker`. Arrow keys move the selection and Enter picks it; a section header folds its section (synced, `collapsed_category_ids`) (#414); the sticker grid does both too |
| Emoji | Search "Find the emoji of your dreams", inspector footer | done | screenshot `emoji_picker_search` |
| Emoji | Skin tones (6) | done | `expressions/skin_tone.rs` |
| Emoji | Emoji the user cannot use hidden, with the premium banner | done | `expressions/mod.rs` |
| Emoji | Frecency `log2(count+1) · 0.5^(age / 7 days)`, 200 keys, synced in `synced_preferences` | done | `flaxative-emoji`, `flaxative-core/src/chat/expressions.rs`. Partial: no base hash or conflict handling on the synced write (#308, #348); one writer of the snapshot (#370, #373) |
| Stickers | 120 px tracks, 4 per row; sent alone, or held as the pending sticker when the composer has text | done | `expressions/stickers.rs`; screenshot `sticker_picker`. Arrow keys move the selection and Enter in the search picks it; a section header ("Frequently used" or a community) folds it, synced as `sticker_picker.collapsed_category_ids`, not while searching (#414). Stickers, saved media and GIFs sent from the pickers show as pending messages (with the sticker or the file) and as failed messages with Retry (#374). Partial: the pending sticker is not drawn (#374) |
| Media | Saved media tab | done | `expressions/memes.rs` |
| GIFs | Masonry `floor((w+8)/208)` in 2..=8 columns, search debounce 350 ms, suggest 250 ms, skeleton after 800 ms; views default, trending, favourites | done | `expressions/gifs.rs`; screenshots `gif_picker_categories`, `gif_picker_results` |
| GIFs | Choosing sends the page URL (auto-send; Shift inserts) and `POST /gifs/register-share` | done | `flaxative-core/src/chat/expressions.rs` (`ApiRequest::RegisterGifShare`) |

## Message rendering (spec §3.5)

`feat/channel/components/*`, `feat/theme/styles/Message.module.css`; native
`widgets/message_row.rs`, `widgets/message_content/`, `widgets/message_list/`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Messages | Layout tokens (avatar 2.5 rem, gutter 0.75 rem, line 1.375 rem) and grouping rules | done | `widgets/message_row.rs`, `flaxative-core/src/messages.rs` |
| Messages | Compact display mode, message-group spacing | done | Appearance → Messages (Settings 11, 12): Comfy and Dense, the space between message groups, "Hide user avatars", the chat font size; screenshots `settings_appearance_dense`, `chat_dense`, `chat_dense_avatars`. Partial: Dense's hanging indent, inline "(edited)" and the compact reply spine are not drawn (Settings 11) |
| Emoji | Emoji 1.5 em inline as images; jumbo 3 rem for ≤30 emoji-only | done | `widgets/inline_flow.rs`, `widgets/emoji.rs`; screenshots `rich_text_emoji`, `rich_text_jumbo`. A paragraph with right-to-left text keeps its emoji as images too: the flow orders each line by the bidi algorithm on a left-to-right paragraph, as the browser (`inline_flow::reorder_bidi`); profile bios draw their emoji as images (`profile_popout::bio_view`, `bio_emoji_urls`) (#295). A right-to-left paragraph without emoji is still drawn by iced's `rich_text`, which aligns it to the right where the original keeps it left |
| Messages | Code blocks highlighted | done | `widgets/rich_text/highlight.rs`; screenshots `code_block_highlighted`, `code_block_typescript`. All 30 languages of the original's list, the ten syntect lacks from grammars vendored in `crates/flaxative-ui/assets/syntaxes/` (Daily use 10, #293) |
| Attachments | One image fitted to 550 × 350; 2–10 in the fixed mosaic; 4 px gap, cover | done | `message_content/mosaic.rs`; screenshots `attachments_mosaic_4`, `attachments_mosaic_7`. The proxy is asked for each picture at its own aspect (`resolveProxyRequestSize`, `media_urls::proxy_request_size`), and one drawn alone is never cropped (#1563) |
| Attachments | ThumbHash placeholder fading to the image | done | `images.rs` (`placeholder_from_thumbhash`) |
| Attachments | Hover toolbar (Delete, Download, Favorite) | done | `message_content/attachments.rs`; screenshot `attachment_hover_toolbar`; "Add to saved media" in `modals/add_saved_media.rs` (Daily use 37a, #376) |
| Attachments | File card 400 px (icon box, name, size, download) | done | `message_content/file_card.rs`; screenshot `attachment_file_card` |
| Attachments | Inline preview of text and code files | done | `message_content/file_card.rs`. Partial: the card has no preview yet, the UI cannot fetch the file's text (#377) |
| Attachments | Audio card (play, seek, rate) | done | `message_content/audio.rs`; screenshots `attachment_file_card`, `audio_player_playing`: progress, `M:SS / M:SS`, seek (bar, ←/→ 5 %), rate, volume, star (Daily use 25, 37a; #378, #352). Partial: the play button stops instead of pausing (the store has no pause for attachments); voice messages have no waveform bars yet |
| Attachments | Video poster + play | done | Partial: in-window playback is Text chat 67 / 68 (#407, #408) |
| Attachments | Spoiler cover with the "Spoiler" pill; "ALT" badge; "This attachment has expired" | done | `message_content/spoiler.rs`, `message_content/attachments.rs`; screenshot `attachment_spoiler` |
| Media proxy | `format=webp`, sizes snapped to the media-proxy list | done | `flaxative-core/src/media_urls.rs` |
| Lightbox | Media viewer: backdrop, fit, name and "n / m", previous / next, zoom, toolbar | done | `screens/main/media_viewer.rs`; the picture asked for whole and contained in the window (#1563); screenshots `media_viewer`, `media_viewer_toolbar`: Copy media, Favorite, Delete attachment, Forward media (Daily use 37a, #376) |
| Embeds | Duplicates dropped; media-only embeds (image, GIF, GIFV, video, audio, YouTube) | done | `message_content/embed_media.rs`; screenshot `embed_gifv`. GIFVs in the thread side panel play as in the channel (#475). Partial: a click on a GIFV embed does not open the lightbox, and the video player takes its keys only under the pointer (#475); NSFW-flagged embeds get no spoiler cover (#382) |
| Embeds | Rich card: colour bar, provider, author, title, description (Markdown in rich and Bluesky only), fields grid, thumbnail, footer | done | `message_content/embed.rs`; screenshots `embed_rich_fields`, `embed_article`. Partial: spoilers in embeds have no reveal state of their own (#381) |
| Embeds | Galleries of ≤10 images sharing a URL | done | `embed::gallery_placement`: the attachment mosaic's grid across the card's 432 px (#319). Partial: not opened in the lightbox (#319) |
| Embeds | YouTube: poster with Play and "Open in new tab", an iframe after Play | done | `message_content/youtube.rs`; screenshot `embed_youtube`. Partial: no iframe; Play opens the video in the browser (spec §15) |
| Embeds | Suppress-embeds X (author or MANAGE_MESSAGES) with its confirm | done | `message_content/embed.rs`, `message_actions/confirm.rs` |
| Stickers | 10 rem square, contain | done | `message_content/sticker.rs`; screenshot `attachment_file_card` |
| Replies | 2 px spine, 16 px avatar, name at 64 % role colour, one line; "Message contains attached media", "Original message was deleted", "Original message failed to load"; click jumps with the highlight | done | `message_content/reply_preview.rs`; screenshot `message_reply` |
| Forwards | Bar, "Forwarded", the snapshot's content, attachments and embeds | done | `message_content/forward.rs`; screenshot `message_forwarded` |
| Messages | Mention highlight with its bar; "(edited)" with the 750 ms tooltip | done | `widgets/message_row.rs`; screenshot `message_reply` |
| System messages | Strings of `SystemMessageUtils.tsx`, the pin message with its two links, the join rotation | done | `message_content/system.rs`; screenshot `message_system_pin`; call messages with their `call`: ended (how long), missed, "Join the call" (#375) |
| Reactions | Pills, mine in the brand tint, add-reaction button, tooltip after 500 ms | done | `message_content/reactions.rs`; screenshot `message_reactions`. The add-reaction button opens the emoji picker beside it for its message, under any kind of message (#1514; it did nothing before). The tooltip fetches the first three reactors when it opens (#337); animated emoji follow "Play animated emoji", else play while the pill or its tooltip is hovered |
| Reactions | `MessageReactionsModal` | done | `modals/reactors.rs`; screenshot `reactors_modal` |
| Reactions | Optimistic, 429 retried with 2^n s backoff (≤3), reverted on failure | done | `flaxative-core/src/chat/reactions.rs` |
| Polls | `Poll.tsx`: vote, change and remove a vote, "Show results", results with the winner, live counts (`MESSAGE_POLL_VOTE_*`, `MESSAGE_POLL_OWN_VOTES_UPDATE`), hidden counts | done | `message_content/poll.rs`, `flaxative-core/src/chat/polls.rs`, `messages/polls.rs` (#3). Counts that no event carries are fetched after an event, at most every 10 s, where the original asks every 10 s. Partial: own icons for the bar chart, the winner and moderators; no bar animation, no narrow card layout, no arrow keys between answers |
| Polls | `PollResultMessage.tsx`: the winner or the tie, "View poll" | done | `message_content/poll.rs` `result_view` (#3) |
| Polls | `PollVotersModal`; "End poll now" with its confirm | done | `modals/poll_voters.rs`, `message_actions/confirm.rs` (#3) |
| Dividers | Date divider; new-messages line with "NEW"; `NewMessagesBar` "{n} new since {time}" + "Mark read" | done | `widgets/message_list/dividers.rs`; screenshot `message_list_new_divider`; "Mark as read" takes a scrolled-up list to its end (`MessageList::to_end`, #418) |
| Dividers | "You're viewing older messages" / "Jump to present" | done | `screens/main/messages.rs`; screenshot `jump_to_present` |
| Read state | Ack only when the newest message is visible, the window focused and the list at the bottom (#60) | done | `flaxative-core/src/chat/navigation.rs`. A manual ack ("Mark as unread") sends `mention_count` (Daily use 22a, #303) |

## Message actions (spec §3.6)

`MessageActionBar.tsx:463-690`, `MessageContextMenu.tsx:423-664`; native
`screens/main/message_actions/`, state in `flaxative-core/src/chat/actions.rs`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Hover bar | 3 quick reactions, a divider, Add Reaction, Edit or Reply, Forward, More (upstream #4878: no Create thread here, it stays in the expanded bar and the menu) | done | `message_actions/hover_bar.rs`, `chat/actions.rs` (`compact_bar`); screenshot `message_hover_bar` |
| Hover bar | Shift expands it: Copy message ID, Copy message link, Mark as unread, Bookmark/Remove bookmark, Pin/Unpin, Create thread, Reply, Add Reaction, Edit, Forward, Delete or More (upstream #4876, #4878) | partial | `chat/actions.rs` (`expanded_bar`). The bookmark state is asked for when the bar expands or the menu opens, and again after 10 minutes or a resumed session, as in the original (`chat/saved.rs`, `SavedMessageState.ts`). Unlike there, a failed request is put off for a while, and a server that does not tell the state has the newest page of the bookmarks loaded instead. Partial: a click before the answer saves, where the original waits for the answer and then toggles; there are no "added" and "removed" toasts. The bookmark icon is the filled one in both states |
| Hover bar, context menu | Edit is shown disabled with the reason in a closed or locked thread; in the compact bar only when Reply is not available | done | `chat/thread_admin.rs` (`edit_block`), `ActionBlock::text` |
| Composer | In a closed or locked thread the Up key edits nothing, and an edit open when the thread closes is not saved | done | `chat/composer.rs` (`save_edit`): the text stays in the open edit and a toast says why. Partial: a double click on your own message says why too; the original replies |
| Context menu | 4 quick reactions, "Add reaction" submenu (16 + "Other reaction…"), "View reactions" | done | `message_actions/menu.rs`; screenshot `message_context_menu` |
| Context menu | Edit, Reply, Forward, Create thread; Copy message, Pin/Unpin, Bookmark, Mark as unread, Copy message link, Suppress embeds; Remove reactions, Remove all reactions, Delete message; Copy message ID | done | `message_actions/menu.rs`; screenshot `message_context_menu`. Partial: long labels wrap over the next row (#367) |
| Context menu | Speak message | done | read aloud Task 14 (#1239, #928): "Speak message" after "Copy text" for text that is not blank, "Stop speaking" while anything speaks or waits (the menu closes on the click, spec §9.5); `flaxative-core::chat::actions`, `ui/screens/main/message_actions`; screenshots `message_context_menu`, `message_menu_stop_speaking` |
| Context menu | Report message | done | the last row of the danger group when `canReportMessage`; the server-driven report modal `modals/report.rs` (Daily use 23, 39; `docs/parity/dailyuse.md`) |
| Context menu | "Search with…", translators, reverse image search | later (20) | spec §17 Q5; the parity remainder (Settings spec §4.2, #1243) |
| Failed messages | "Try again", Delete | done | `widgets/message_row.rs` ("Retry") |
| Confirms | Delete, Pin, Unpin, Suppress embeds; Shift-click skips them | done | `message_actions/confirm.rs`; screenshot `delete_confirm` |
| Forward | Modal: up to 5 destinations, "Add a comment (optional)", "Send ({n}/{limit})" | done | `message_actions/forward.rs`; screenshot `forward_modal` |
| Announcements | Publish (crosspost) in the hover bar and the menu | done | `announcements/publish.rs`; see "Channel types" |

## Search, pins, inbox, threads, DMs (spec §3.7)

Native `screens/main/search/`, `pins.rs`, `inbox.rs`, `threads/`, `dms/`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Search | Header bar; popout with Recent searches, Filters, Users, Channels, Dates; every filter of `SearchQueryParser.ts` and `-` negations | done | `search/bar.rs`, `search/suggestions.rs`, `flaxative-core/src/chat/search.rs`. Recent searches per guild (DMs per channel) kept in `[chat.recent_searches]`, dates in the local UTC offset (Daily use 7, #315). ↑ and ↓ step through the popout's rows and Enter picks one; the bar's magnifying glass carries the scope's badge and opens the scope menu under the bar; "Clear" in the recent searches' header forgets them; a pagination "…" becomes the page-number field (#395). Partial: suggestions are for the word at the end of the text, not at the cursor (iced's text input does not report its cursor) (#395) |
| Search | Results panel 420 px: "{total} results", Sort and Scope, runs grouped by channel, "Jump", 25 per page | done | `search/results.rs`; screenshot `search_results`; a superseded answer is dropped (#353) |
| Search | "Indexing channel" polled at 1500 ms × 1.25 up to 5000 ms; "No results" | done | screenshot `search_indexing` |
| Pins | Popout "Pinned messages" 480 × 640, infinite load at 80 %, empty and end states, Jump | done | `pins.rs`; screenshot `pins_popout`. Resizable from its bottom and left edges (min 320 × 200), the size kept on this machine (`popout_resize.rs`, #395) |
| Pins | Unpin X: "Unpin message" / "Send this pin back in time?" / "Unpin it" | done | `pins.rs`, `message_actions/confirm.rs` (#477); Shift skips it |
| Inbox | "Bookmarks" and recent mentions tabs | done | `inbox.rs`; screenshot `inbox_bookmarks`. Resizable from its bottom and left edges (min 440 × 400), the size kept on this machine (`popout_resize.rs`, #395). Card headers start with the community's icon (or a DM's avatar, a group's picture), as `ChannelSourcePreview`; a mention's X is "Remove mention"; each list loads its next page past 80 % of its scroll (#395). Partial: recent mentions have no filter menu ("Mark as read", the @everyone / role / community filters synced as `recent_mentions = 41`, not in the client's preferences yet) (#395) |
| Inbox | Favorites library (`features/favorites`): search, tags, adding links in bulk, upload, import and export | done | `inbox/favorites.rs`; upstream #4642, #4752. Search runs on Enter or "Search all", not while typing. A message bookmark is created in the library, or as a saved message when the library is missing or not ready; its copy is shown while the original is available, not hidden and in a channel the user is known to be able to read now (the original client also shows copies of unavailable ones). Bookmarks follow `FAVORITE_ITEM_*`; media does not. Partial: no import and export archives, boot cache, live sync of media, restore, bulk delete, drag and drop, alt text or search filters (#9). The gateway's `FAVORITES` flag is not sent: with it Ready leaves `favorite_memes` empty, which the saved media picker reads |
| Inbox | "Unread" tab | later (20) | not in spec §3.7's scope; the parity remainder (Settings spec §4.2, #1243) |
| Threads | Chip under the parent (name, count, last message) | done | `threads/chip.rs`; screenshot `thread_chip` |
| Threads | Side panel 360–900 px (default 450) | done | `threads/panel.rs`; screenshot `thread_panel` |
| Threads | Sidebar thread list with its spine | done | `screens/main/sidebar.rs`; screenshot `thread_chip` |
| Threads | Create pane | done | `threads/create.rs`, with the "Private thread" switch (#478) and the starter message composer, sent into the new thread once it is created (#392), with files picked by its plus button (`FileDialog::ThreadStarter`, the tray with "Remove attachment" and drag to reorder, kept per channel as the original's `thread-create:{parent}` draft). Its plus button opens the file dialog at once (no plus menu), the starter's files carry no spoiler or description, and stickers and saved media are not offered |
| DMs | List rows 2.625 rem, 32 px avatars with status, group member count, avatar cluster (#207), close X, "Direct messages" with "Create DM" | done | `dms/mod.rs`, `widgets/group_avatar.rs`; screenshots `dm_list`, `dm_list_typing`. A muted conversation's row is at half opacity in `--text-tertiary-muted` (`.dmItemMuted`, #633). While a recipient types, the status dot becomes the typing pill (`isTyping`, `DmRowModel::typing`, `avatar::view_typing`, #383); its dots stay lit (no blink, as the original's while the window is unfocused) |
| DMs | Unread DMs in the guild rail (#783): each DM or group DM with unread messages as its own 44 px entry between the DM button and the communities, most recent first; avatar without presence dot or the group's picture, unread pill, mention badge, name tooltip; muted ones dimmed, DMs of blocked users left out; the voice badge while somebody is in its call (#1579); click opens it, right press opens its DM menu; gone once read | done | `selectors::rail_dms`, `guild_rail.rs`; screenshot `rail_unread_dms`. Partial: the pinned entry of an active DM call, the hover-deferred reordering and exit animation, the "collapse inline DMs" preference |
| DMs | Header: avatar, call buttons, Pins, "Create group DM" / "Add friends to group", "Show members" | done | `dms/mod.rs`, `header.rs`; screenshot `group_dm_welcome`. Partial: the group DM goldens predate Text chat 30's header (#455) |
| DMs | "Select friends" modal (max = cap − 1) | done | `dms/friend_picker.rs`; screenshot `friend_picker`. Escape closes it, and the group settings (their crop step first) (#383). Partial: which cap (#423) |
| DMs | Group settings: "Group icon", "Group name" ≤100, "Remove icon" | done | `dms/group_settings.rs`; screenshot `group_settings`. The icon is previewed, cropped (Daily use 33, 37a) and sent by the runtime (Daily use 28, #317, #372, #397) |
| DMs | Welcome sections ("Say hi to **{name}**…", "Welcome to **{name}**…") | done | `dms/welcome.rs`; screenshot `group_dm_welcome`. The DM welcome's friend buttons and the leave-group confirm are Daily use 33 (#383) |
| DMs | Friends page and relationship management beyond the picker | done | `screens/main/friends/`, `screens/settings/blocked_users.rs`, the user and DM menus (Daily use 15, 31, 33; `docs/parity/dailyuse.md`) |

## Settings (spec §3.8)

The per-setting statuses are in `docs/parity/settings.toml`; this is the screen-level view.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Settings | "Chat settings" tab: Display (media display, link previews, reactions, spoiler content), Input ("Turn text smileys into emoji") | done | `screens/settings/chat.rs`; screenshot `settings_chat` |
| Settings | Links: "Strip tracking parameters from URLs" (synced `sanitize_urls`) | done | `screens/settings/chat.rs`. Partial: `sanitize_urls` vs the expressions sync (#318) |
| Settings | Links: "Trust all external links" | done | The per-host trust of the external link warning (Text chat 43); the switch in Advanced → Chat, over the synced trusted domains (Daily use 22c, 37c; #417) |
| Settings | Search engines, translators, reverse image search | later (20) | spec §17 Q5; the parity remainder (Settings spec §4.2, #1243) |
| Settings | Advanced → chat controls (action bar, media buttons, autocomplete sources, input buttons, double-click, hide muted channels, keep attachments, scroll on send, auto-send GIFs, GIF favourites as saved media, upload before sending, skip "Mark all as read" confirm) | done | `screens/settings/advanced_chat.rs`; screenshot `settings_advanced_chat`. Partial: hide muted channels is stored only, channel muting is sub-project 6/7 (#318) |
| Settings | Spellcheck | later (17) | spec §1; interface language and spellcheck (Settings spec §4.2, #1240) |

## Channel types (spec §18.2)

Sidebar and views of every text channel type (Text chat 43–48); native
`screens/main/sidebar.rs`, `forum/`, `threads/`, `announcements/`, `dms/notes.rs`,
`modals/external_link.rs`, state in `flaxative-core/src/chat/{channel_kinds,forums,threads,
thread_admin,announcements,links}.rs`.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Sidebar | Icons of every type (mature / locked / plain, `ChannelUtils.tsx:109-189`); text bucket before voice | done | `screens/main/sidebar.rs`, `theme/icons.rs`; screenshot `sidebar_channel_types` |
| Sidebar | Forum and media rows show unread from their posts (`hasForumUnread`) | done | `flaxative-core/src/chat/forums.rs` |
| Sidebar | Type labels ("Text", "Text (mature)", …) as the name of a channel without one | done | `flaxative_core::channels::type_label`, `main::channel_name`, channel mentions (#479) |
| Forum | Header without the members toggle and pins; "Post guidelines" collapsed | done | `forum/mod.rs`, `forum/guidelines.rs`; screenshot `forum_list` |
| Forum | Search card ("Search or create a post...", "New post", Shift+Enter, counts, "Clear") | done | `forum/toolbar.rs`; screenshot `forum_list` |
| Forum | "Sort & view" popout (Sort by, View as), tag pills with "Clear", `default_tag_setting` | done | `forum/sort_popout.rs`, `forum/toolbar.rs`; screenshot `forum_sort_popout` |
| Forum | Post list: pinned first, active, "Older posts", "Load older posts"; list and gallery; skeletons, empty, no match, error, indexing | done | `forum/post_list.rs`; screenshots `forum_list`, `forum_gallery`, `forum_empty` |
| Forum | Post card: pin, "New", tags "+N", title, preview, default reaction, count, new messages, last activity, thumbnail / 4:3 media | done | `forum/post_card.rs`; screenshots `forum_list`, `forum_gallery` |
| Forum | Post card: the starter's other reactions as reaction pills, one line and "+N", a click toggles the user's own (#620; beyond the original, whose card shows only the default reaction) | done | `forum/post_card.rs`, `reactions::pill_button`; screenshots `forum_list_reactions`, `forum_gallery_reactions` |
| Forum | Archived-post filter "Show": Active (default: pinned and active posts, no "Older posts", no archived page loaded, a quiet "Show archived posts" at the end that chooses All) / Archived (only archived posts, paged, "Load older posts") / All (the original's list); a fourth group of "Sort & view" (media channels too), named on the pill when not the default ("Sort & view (Archived)"); ignored while searching; remembered per forum in the local settings (`[[chat.forum_filters]]`, at most 100, the most recent first). Archived cards show `Archive` "Archived" in the footer and a quieter title (list and gallery). **Divergence (#780, Charles 2026-11-17):** the original has no such filter (it always lists archived posts under "Older posts", loading the first 25 when there are fewer than 25 active posts) and does not mark archived cards | done | `flaxative-core/src/chat/forums.rs` (`ArchivedFilter`, `ForumFilters`), `flaxative-platform/src/settings.rs`, `forum/sort_popout.rs`, `forum/post_list.rs`, `forum/post_card.rs`; screenshots `forum_sort_popout`, `forum_active_show_archived`, `forum_all_archived_list`, `forum_all_archived_gallery` |
| Forum | Card context menu "Pin post" / "Unpin post", "Edit tags" | done | `forum/mod.rs`, `forum/tags_modal.rs` |
| Forum | Loading: thread sync, archived search (202 retry), archived fallback, `post-data`, op 28 forum unreads | done | `flaxative-core/src/chat/forums.rs`; the archived fallback asks for 25 a page (`FORUM_ARCHIVED_PAGE`, #454), the thread browser 50 (`ARCHIVED_PAGE`) |
| Forum | Opening a post in the side panel; Shift+click full view; `ForumPostActions` (React to post, Follow, Copy post link) | done | `forum/post_actions.rs`, `threads/panel.rs`; screenshot `forum_post_panel` |
| Forum | New-post composer: title, body, attach, emoji, tags (5, required, moderated), preview, "Post", errors and slowmode | done | `forum/composer.rs`, `forum/composer_tags.rs`; screenshots `forum_composer`, `forum_composer_tags` |
| Forum | Forum channel settings (tags, default reaction, layout, sort, guidelines editing) | later (10) | the forum and media Overview and the tags editor (Server administration spec §3.1 rows 51–53, §16); until then a forum's settings have the Permissions tab only; `fluxer-proto` types the endpoints |
| Media | Always gallery, no "View as"; "Add a description (optional)"; image or video required | done | `forum/media.rs`; screenshots `media_composer`, `media_channel` |
| Media | `HIDE_MEDIA_DOWNLOAD_OPTIONS` hides download, open in browser and copy | done | `screens/main/media_viewer.rs`; screenshot `media_post_no_downloads` |
| Link | A click opens `channel.url`; `ExternalLinkWarningModal` with "Always trust **{hostname}**"; every external link uses it | done | `modals/external_link.rs`, `flaxative-core/src/chat/links.rs`; screenshot `external_link_warning` |
| Link | Invite URLs open the invite modal | done | an invite card under the message joins, a click on the link text opens the accept modal (Daily use 16a, 34a; `docs/parity/dailyuse.md`) |
| Link | Mature-content channel gate (`MatureContentChannelGate`) | later (20) | no NSFW gate anywhere in this client (spec §15); the parity remainder (Settings spec §4.2, #1243) |
| Announcements | Publish with its confirm; "Published" once crossposted; publish nudge with "Don't show again" | done | `announcements/publish.rs`, `announcements/nudge.rs`; screenshots `announcement_publish`, `announcement_nudge` |
| Announcements | "Follow" in the header; "Follow this channel" modal | done | `announcements/follow.rs`; screenshot `follow_modal`. Partial: the original's content-warning and age filters of the target list (no NSFW model in this client) |
| Announcements | Crossposted copies: community badge, no reply preview, `CrosspostCommunityCard` | done | `announcements/crosspost_card.rs`; screenshot `crosspost_copy` |
| Threads | Full view: parent crumb, mute, "Threads", members (op 14 thread member lists) | done | `threads/full_view.rs`, `threads/crumb.rs`, `threads/members.rs`; screenshot `thread_full_view`. Partial: no hoisted-role groups in the members popout (the rows carry no roles) |
| Threads | `ThreadWelcomeSection`; `THREAD_STARTER_MESSAGE` with the 8 px divider; `THREAD_CREATED` in the parent | done | `threads/welcome.rs`, `threads/starter.rs`; screenshot `thread_starter_message` |
| Threads | Composer notices: locked, closed, "Join this thread" | done | `threads/notices.rs`; screenshot `thread_locked_notice` |
| Threads | Private threads: leave confirm, "Remove from thread", "Allow anyone to invite" | done | `threads/menu.rs`, `threads/members.rs`, `threads/settings.rs`; created from the create pane's "Private thread" switch (#478) |
| Threads | Thread browser: tabs, search, Joined / Other, "Load more", "Create thread" | done | `threads/browser.rs`; screenshot `thread_browser` |
| Threads | Thread menu and settings (edit, close, lock, delete, copy id, leave; name, slowmode, auto-archive, invitable) | done | `threads/menu.rs`, `threads/settings.rs`; screenshot `thread_settings` |
| Threads | Add people to a thread | not planned | no "add to thread" UI exists in the original (spec §18.2.5) |
| Voice text | The text chat of a voice channel is the full text-chat view, with its unread count on the call surface | done | `screens/main/call/compact.rs`, the unread count in `header.rs`; screenshot `call_view_compact` |
| Personal notes | Fixed first DM entry, notes header, `PersonalNotesWelcomeSection`, "Purge personal notes" | done | `dms/notes.rs`; screenshot `personal_notes_welcome`; the composer reads "Message Personal notes" (#451) |
| Gating | Thread types only for thread-enabled guilds | done | `flaxative-core/src/chat/threads.rs` |
