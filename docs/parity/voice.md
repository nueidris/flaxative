# Voice parity

Where the native client stands on every piece of the original client's voice UI (Voice
research facts §7 "Voice UI inventory") and on every voice setting (facts §8), as of the end
of the Voice sub-project's UI work (Voice plan, Task 24), with the rows of screen share
resolved by Screen share plan, Task 29 (the screen-share UI item by item is
`docs/parity/screenshare.md`). The per-setting list of the
settings pages is `docs/parity/settings.toml`; this file is the feature-level view, and the
voice rows of that list are summarised under "Voice settings" below.

Status is one of:

- `done`: built; the last column names the native module and, after "Partial:", what of the
  original is still missing.
- `later (N)`: built by sub-project N of the program overview (2 = Voice, 3 = Screen share,
  4 = Text chat, 5 = Camera, 6 = Desktop shell, 13–20 = the follow-ups of User settings, Settings spec §4.2, with 20 = the parity remainder).
- `not planned`: will not be built; the last column says why.

`cargo xtask parity-check` (part of `cargo xtask ci`) fails when a row has no status, a
`later` names no sub-project, or a `not planned` gives no reason. Fork paths are under
`fluxer_app/src/features/`; native paths under `crates/flaxative-ui/src/`.

The voice gaps still open in sub-project 2 are tracked in #142.

## Sidebar

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Sidebar | `VoiceParticipantsList.tsx` | done | `screens/main/voice_participants.rs` (`participant_rows`), screenshot `sidebar_voice` |
| Sidebar | `VoiceParticipantItem.tsx` (device icon from `is_mobile`) | done | `voice_participants.rs`, with the users' own avatars; the row of this client's own connection has `.participantRowCurrentConnection` (hover background, primary text and device icon) while not speaking (`DeviceModel::current`, #111) |
| Sidebar | `GroupedVoiceParticipant.tsx` (several devices) | done | "(N)" expander in `voice_participants.rs` |
| Sidebar | `VoiceStateIcons.tsx` | done | `widgets/voice_state_icons.rs` |
| Sidebar | `CollapsedCategoryVoiceParticipants.tsx` | done | `voice_participants::collapsed_category`, `collapsed_channel`; the users of all the category's voice channels sorted together by name (`selectors::voice_channels_participants`, #111) |
| Sidebar | `VoiceChannelUserCount.tsx` | done | `voice_participants::user_count_badge`: the two cells and the notch, hidden while the row is hovered; the limit from `voice::user_limit` (Daily use 36, #107) |
| Sidebar | `ChannelItem.tsx` (voice channel row) | done | `screens/main/sidebar.rs`: a click joins, a second click selects; "in the channel" is this client's own connection (`voice_participants::client_in`), not a voice state of another device (#111) |
| Sidebar | `VoiceParticipantItem.tsx` drag (`DragItemType.VOICE_PARTICIPANT`, with MOVE_MEMBERS) onto a voice channel's row (`ChannelItem.tsx:346-370`) | done | `screens/main/sidebar.rs` over `widgets/reorder.rs` (#1555): each participant is a row of the channel list, dragged where the viewer holds MOVE_MEMBERS in its channel; only the channels "Move to…" lists take it (`participant_menu::can_drop_on`), highlighted as `.channelItemOver`; the drop sends "Move to…"'s request (`participant_menu::drop_actions`); one's own row joins the channel, as the original; a click opens the profile on the release; screenshot `sidebar_dragging_participant`. Differs: a user on several devices is dragged as one row (all devices move, as their row's "Move all devices to…"), not one device row at a time |
| Sidebar | `UserArea.tsx` (mute, deafen, settings) | done | `screens/main/user_area.rs`, server-mute and suppressed variants |
| Sidebar | `VoiceConnectionConfirmModal.tsx` with `checkMultipleConnections` (`VoiceChannelConnector.tsx`): "Voice connection confirmation" when the user joins a channel they are in on another device; "Switch to this device", "Just join (keep other connections)", "Do nothing, I don't want to join"; at the channel's connection limit only switch or cancel | done | `flaxative_core::voice::confirm` (#1539): asked by every join (sidebar click, call view, move, DM call answer and start, "Try again", watching a stream elsewhere, the rejoin after a restart), not by a gateway reconnect nor without a live gateway; "Switch" sends the original's op 4 with no channel for each other connection, then joins; "Just join" mutes or deafens nothing, as the original; `modals/voice_connection_confirm.rs`, screenshots `voice_connection_confirm`, `light_voice_connection_confirm`, `voice_connection_confirm_devices`. Differs (deliberately): a connection of this client's own earlier gateway sessions (the cached READY's, after a crash or restart) is not another device; it is ended with the join instead of being asked about |
| Sidebar | `startAfkTracking` / `moveToAfkChannel` (`MediaEngineFacade.ts`), `shouldMoveToAfkOnTick` (`VoiceAfkTracking.ts`): every 10 s in a guild voice channel, the client moves itself to the guild's AFK channel once the user, sending no voice, has been inactive (`Idle.getInactiveDurationMs`) for the guild's `afk_timeout` (none without an AFK channel, in it, or with a timeout of 0) | done | `flaxative_core::voice::afk` (#1554): the call's account, the guild's own `afk_timeout`, the inactive time of the own status (OS idle time, and the own voice sent in the call restarts it, #1008); the move is a click's op 4 with the connection id, so the AFK channel's permissions decide and a refused move leaves the call where it is; logged at info without names; devserver test `voice_runtime::idle_call_moves_to_the_afk_channel`. Differs (deliberately): a refused move is not tried again every 10 s, only after the user has been active again |

## Connection panel

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Connection panel | `VoiceConnectionStatus.tsx` / `VoiceConnectionStatusInner.tsx`: "Connecting...", connected, "Connection failed" with Try again and Dismiss | done | `screens/main/voice_panel.rs`, screenshots `voice_panel_connected`, `voice_panel_failed` |
| Connection panel | "Ping: {n}ms" and "Measuring latency..." (signal RTT every 2000 ms) | done | `voice_panel.rs` signal icon and tooltip |
| Connection panel | "Jump to …" (the channel name jumps to the call) | done | `voice_panel.rs` `Message::JumpToCall` (`NavAction::CurrentCall`), test `voice_panel::the_channel_line_jumps_to_the_call` (#1243). Partial: no underline on hover (the pointer shows the link); the "Jump to {name}" label is the original's aria label, and this client has no accessibility tree |
| Connection panel | "Show call avatars" and "Show connection ID" toggles | later (2) | the settings are stored (`show_connection_avatar_stack`, `show_connection_id`) but no view reads them yet (#142) |
| Connection panel | `VoiceDetailsPopout.tsx`: ping graph, average ping, duration, participants, endpoint copy | done | `screens/main/voice_details.rs`; the endpoint and the duration for the whole call (#122, #109) |
| Connection panel | `VoiceDetailsPopout.tsx`: send/receive bandwidth ("Advanced") | later (20) | the room reports no transport statistics yet; the parity remainder (Settings spec §4.2, #1243) (#142) |
| Connection panel | `LocalParticipantControls.tsx`: screen share and soundboard buttons (equal columns, 4 px apart; the soundboard only once connected to a guild channel, its popout `top-start` above the button) | done | `screens/main/voice_panel.rs`, screenshots `voice_panel_connected`, `voice_panel_soundboard`; the camera button first in the row (Camera 14, `docs/parity/camera.md` row 6, screenshot `voice_panel_camera_on`). Partial: no keybind in the soundboard tooltip (later, 6) |
| Connection panel | `AudioProcessingButton.tsx`, `AudioProcessingModal.tsx` | later (20) | the same choices are in Settings → Voice & video; the parity remainder (Settings spec §4.2, #1243) (#142) |

## Control bar

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Control bar | Soundboard button | done | `screens/main/call/control_bar.rs` opens the soundboard popout |
| Control bar | Mute, with the input settings menu | done | `control_bar.rs`; Partial: no input menu, a right-click opens Settings → Voice & video |
| Control bar | Deafen, with the output settings menu | done | `control_bar.rs`; Partial: no output menu, a right-click opens Settings → Voice & video |
| Control bar | Camera, with its settings | done | `call/control_bar.rs`, `call/camera_menu.rs`, the "Camera preview" modal (Camera 14); item by item in `camera.md` (rows 1–9) |
| Control bar | Screen share, with its menu | done | `screens/main/screenshare/mod.rs`, screenshot `control_bar_sharing`; item by item in `screenshare.md` |
| Control bar | More options | done | `call/control_bar.rs`, `call/more_options.rs` (guild calls): "Grid view" (#935) and "Show non-video participants" (`VideoSettings::show_non_video_participants`, on by default, stored), screenshots `stream_grid`, `stream_grid_streams_only`; "Show my own camera" with "Hide your own camera?" (Camera 16, `camera.md` row 41); Partial: "Prioritize speakers" (#142), the DM region and the debug rows are left out |
| Control bar | Disconnect | done | `control_bar.rs` → `LeaveVoice` |
| Control bar | Stop watching | done | `call/control_bar.rs` (`ControlBarModel::stop_watching`) while a stream is focused, screenshot `stream_focus` |

## Call view

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Call view | `VoiceCallView.tsx`, `VoiceCallLayoutContent.tsx` | done | `screens/main/call/mod.rs`, with the "Join voice" state; screenshot `call_view_4` |
| Call view | `VoiceGridLayout.tsx` | done | `call/grid.rs` (`resolveVoiceGridPackedLayoutMetrics`) |
| Call view | `VoiceParticipantTile.tsx` and `voice_participant_tile/*` | done | `call/tile.rs`, stream tiles `call/stream_tile.rs` (`screenshare.md`), camera video, "Camera loading", "Camera hidden" and disabled locally (Camera 13, `camera.md` rows 31–34); behind the avatar the participant's colour dimmed by 12 % (`getPlaceholderAvatarColor`, `dimColor`: the avatar colour, else the default avatar's, else `#4641D9`; `tile::placeholder_background`, #212) |
| Call view | `CompactVoiceCallView.tsx` | done | `call/compact.rs`, screenshot `call_view_compact` |
| Call view | `VoiceParticipantAvatarList.tsx` | done | the compact view's avatar row |
| Call view | `VoiceCallCornerControls.tsx` | done | `call/corner_controls.rs`, screenshot `stream_focus`; Partial: no "Pop out call" (pop-out windows, 7) |
| Call view | `PiPOverlay.tsx` | done | `call/pip.rs` for a watched stream, screenshots `stream_pip`, `stream_pip_top_left`; dragging to a corner (#934); the original has no camera card (`PiP.ts:7`, `camera.md` row 44). Partial: resizing with 7 |
| Call view | Stream details: none (a Flaxative addition, #1166; the original's closest is the developer-only statistics overlay `voice/diagnostics/VoiceDebugStatsHtml.tsx` and the stream menu's "Copy stats JSON") | done | `call/stream_details.rs`: an info mark on every tile that plays or sends video (watched streams, the own share, cameras, the picture-in-picture card), shown on hover, opens a panel with the codec, resolution and frame rate, encoder or decoder (hardware or software; a software encoder where a hardware one was expected is a warning, with the reason when known), bitrate (of the cap for what is sent), quality limit, layers, the share's sound (counts and kinds, no names), round trip, packets lost, jitter, frames dropped and freezes, and "Copy" as plain text. The model is `flaxative_core::voice::details` (read once a second while the panel is open, `VoiceCommand::ReadStreamStats`), the statistics `flaxative-voice`'s `stats.rs`. Screenshots `stream_details_mark`, `stream_details_received`, `stream_details_sent` |

## DM calls

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| DM calls | `IncomingCallManager.tsx` | done | `flaxative_core::voice::calls` decides what rings; `screens/main/calls/incoming.rs::over` shows it over any screen |
| DM calls | `IncomingCallUI.tsx` (Accept, Reject) | done | `calls/incoming.rs`, screenshot `incoming_call`; Partial: the card cannot be dragged and has no "Ignore" |
| DM calls | `CallParticipantsRow.tsx` | done | `calls/dm_header.rs`, ringing participants dimmed; Partial: no resize by dragging, no ring pulse |
| DM calls | DM header call button (`CallButtons.tsx`) | done | `calls/dm_header.rs` → `StartCall` |

## Soundboard

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Soundboard | `SoundboardPopout.tsx` | done | `screens/main/soundboard/mod.rs`, screenshot `soundboard_popout` |
| Soundboard | `soundboard/SoundboardPicker.tsx` (search, favourites, three per row, per guild) | done | `soundboard/picker.rs` (preview button, guild icons, custom emoji, cooldown countdown: Text chat 56 + 59); favourites synced with the account through `PATCH /users/@me/settings` and `USER_SETTINGS_UPDATE` (Text chat 14 + 61, `apps/flaxative/tests/voice_runtime.rs`) |
| Soundboard | Upload, rename, delete | done | `soundboard/{upload,edit,confirm,trimmer}.rs` and the sound menu (other guilds' sounds, delete confirmation, volume/emoji edit, trimmer: Text chat 56, 58, 59); outline and trim on the blocking pool (`apps/flaxative/src/sound_edit_rt.rs`), local previews and their stop in `audio_rt.rs` (Text chat 61). Native difference: the trimmer decodes only the first 10 minutes of a file and says so (`edit::MAX_EDIT_DURATION`, #410; the original has no cap) |
| Soundboard | `SoundboardEffectEmoji.tsx` variant `tile` (48 px emoji over the sender's call tile) | done | `call/tile.rs` with `soundboard/effect.rs`: the Twemoji SVG or the custom emoji's image (asked for through `media::wanted`; earlier builds drew only a system-font glyph, a music note for a custom emoji, and requested no image), the filled speaker for a sound without an emoji; shown only in the call grid and focus layouts, as in the original (not in the compact view). Partial: no 240 ms pop-in animation |
| Soundboard | `SoundboardEffectEmoji.tsx` variant `inline` (16 px emoji after the name, `VoiceParticipantItem.tsx:290`) | done | `voice_participants.rs` (`ParticipantModel::effect`, `inline_effect`), screenshot `sidebar_voice_effect`; one-device rows only, as in the original. Differs: the sound's name is a tooltip on hover (the original's `title` is inert under `pointer-events: none`). Partial: no pop-in animation |
| Soundboard | Entrance sound of someone joining (`events/EntranceSoundPlay.ts` after the join sound of `VoiceStateUpdate.ts`) | done | `flaxative-core` `voice/entrance.rs`, `voice/live.rs`. Differs (deliberately, asked for in #781): the original plays the `user-join` chime and the entrance sound over it; Flaxative plays the entrance sound instead of the chime. An `ENTRANCE_SOUND_PLAY` that arrives before the voice state means that join makes no chime; one that arrives within 2 s after the join stops the chime (`AudioCommand::StopChime`). Joins of users without an entrance sound, entrance sounds the listener muted or does not hear (deafened), and the joiner's own join chime are unchanged |
| Soundboard | Playing others' and own sounds (`VoiceSoundEffectPlayback.ts`, `SoundboardCommands.ts`) | done | `flaxative-core` `voice/soundboard.rs`. Differs (deliberately, asked for in #869): the original mixes every sound it is sent and leaves spam to the server's limit (10 per 10 s). Flaxative plays one sound per user at a time: a new soundboard or entrance sound of a user stops theirs that still plays (`AudioCommand::StopClip` of that user's clip) and drops theirs still waiting for its file; sounds of different users still mix. Each user is held to 5 soundboard sounds in any 2 s (store clock, sliding window): a sixth of someone else's is dropped (neither shown nor played); the user's own sixth is not sent and the picker shows the cooldown notice until the oldest send leaves the window. A send the server refuses does not count; the user's own sounds relayed back by the server are not counted again. Entrance sounds are not counted but stop the user's playing sound. Per-user mute and volume are unchanged, and the server's 429 cooldown is handled as before |

## Participant context menu

Items of `ui/action_menu/VoiceParticipantContextMenu.tsx` and
`items/VoiceParticipantMenuData.tsx`; the native menu is `screens/main/participant_menu.rs`
(screenshot `participant_menu`). Rows of later sub-projects are left out, not disabled.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Participant menu | View profile | done | the first row, from the user menu's builder, opening the profile in the participant's community (#636); a click on the participant opens the profile popout, "View full profile" the modal (Daily use 38) |
| Participant menu | Mention | done | after "View profile", from the user menu's builder (Daily use 31, #476); Shift+click on the participant mentions too (Daily use 38) |
| Participant menu | Message / Open DM | done | after "Mention", "Open DM" with a confirm for a blocked user (Daily use 31, #476) |
| Participant menu | Change friend nickname, Add note | done | from the user menu's builder (#636): "Add note" ends the first group, "Change friend nickname" (its modal) comes before "Change nickname" |
| Participant menu | Start voice call | done | from the user menu's builder, after "Message", when their DM is known and no call with them goes on (#636); DM calls also start from the DM header (`calls/dm_header.rs`) |
| Participant menu | User volume (0–200 %) | done | `widgets/slider.rs` with the 100 % detent |
| Participant menu | Connection volume | later (2) | the setting `showConnectionVolumeControls` is stored, the slider is not built (#142) |
| Participant menu | Entrance sound submenu (mute, volume) | later (2) | the per-user entrance-sound preferences are not in the store (#142) — Text chat 57 (store) + 60 (menu) |
| Participant menu | Mute playback (local mute) | done | "Mute" |
| Participant menu | Mute soundboard | done | |
| Participant menu | Disable video locally, Show non-video participants | done | `participant_menu.rs` (Camera 16), also in the call's More options menu (`call/more_options.rs`); `camera.md` row 36 |
| Participant menu | Focus / unfocus ("Focus this person", "Focus this device") | done | `participant_menu.rs`, `call/focus.rs` (Camera 16); a watched stream is pinned on its own; `camera.md` rows 36, 39 |
| Participant menu | Pop out user or camera | later (13) | pop-out windows (#994); pop-out windows (Settings spec §4.2, #1236) |
| Participant menu | Preview camera | done | `participant_menu.rs` (Camera 16): the own call tile with the camera off |
| Participant menu | Collapse devices / "N more devices" | done | in the sidebar's device expander, not the menu |
| Participant menu | Copy device ID | done | Advanced → Developer mode (Settings 20): in developer mode the menu of one connection ends with "Copy device ID" (`screens/main/participant_menu.rs`) |
| Participant menu | Self: Mute device, Deafen device | done | the self menu's Mute and Deafen |
| Participant menu | Self: Turn off device camera or stream, Turn off all cameras | done | "Turn off device camera", "Turn off all device cameras" (`participant_menu.rs`, Camera 16; `CameraAction::{TurnOffDevice, TurnOffAllDevices}`, Camera 7) |
| Participant menu | Self: Disconnect device, Disconnect all devices | later (20) | not in the self menu; the voice panel and the control bar disconnect this device; the parity remainder (Settings spec §4.2, #1243) (#142) |
| Participant menu | Disconnect device (another user) | done | "Disconnect device", gated by MOVE_MEMBERS |
| Participant menu | Self: Mute/Unmute all devices, Deafen/Undeafen all devices | later (20) | one device per client in this version; the parity remainder (Settings spec §4.2, #1243) (#142) |
| Participant menu | Voice & video settings | done | |
| Participant menu | Community mute, Community deafen | done | gated by MUTE_MEMBERS / DEAFEN_MEMBERS; the request waits on #134 |
| Participant menu | Move to | done | "Move to…" submenu of the channels the target may connect to |
| Participant menu | Timeout / remove timeout, Kick, Ban, Change nickname | done | the member menu's builders, `menus::user::{change_nickname, moderation_rows}` (Server admin 27); the modals' screenshots in `serveradmin.md` |
| Participant menu | Add / Remove / Accept / Ignore friend, Block / Unblock | done | from the user menu's builder after "Change nickname", with the original's confirms and Shift skip (Daily use 15, 31, #636); no "Friend request sent" row, as the original's participant menu |
| Participant menu | Debug user, Copy user ID | done | `participant_menu.rs`: the advanced group, "Copy device ID" and "Debug user" in developer mode, then "Copy user ID" in every mode; `flaxative-core/src/record_debug.rs`, `screens/main/modals/record_debug.rs`: the record as indented JSON (the wire form, not the web model's `toJSON()`) in a JSON code block, test `settings_advanced_rows::debug_dialogs_only_in_developer_mode` (#1243); test `settings_advanced_rows::the_participant_menu_copies_the_user_id` |
| Participant menu | Stream menu (`VoiceParticipantStreamMenuBuilder.tsx`) | done | the stream section from `stream_menu::items` while the participant shares; item by item in `screenshare.md` |
| Participant menu | Mobile `VoiceParticipantBottomSheet.tsx` | not planned | the native client is desktop only |

## Stats for nerds

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Stats for nerds | `useStatsForNerds.ts`, `VoiceStatsForNerdsPresenter.ts`, `StatsForNerdsCopy*.ts` | later (20) | needs the room's transport and codec statistics; the per-video ones are in the stream details panel (#1166, "Call view" above); the parity remainder (Settings spec §4.2, #1243) (#142) |

## Voice settings

The fields of the original's `VoiceSettings` store and the voice keybinds (facts §8). The
settings page is `screens/settings/voice_video/` (screenshot `settings_voice`); the store is
`flaxative_core::voice::settings`, persisted with the rest of the local settings.

| Area | Original | Status | Native client |
| --- | --- | --- | --- |
| Voice settings | `inputDeviceId`, `outputDeviceId` | done | "Input device", "Output device"; the default device is marked |
| Voice settings | `videoDeviceId` | done | `VoiceSettings::video_device`, chosen in Settings → Voice & video and the camera menu (Camera 14, 15) |
| Voice settings | `inputVolume`, `outputVolume` (0–200) | done | |
| Voice settings | `echoCancellation` | done | Partial: the audio stack has no echo canceller yet (spec Q3, #90), so the switch is shown disabled and marked unavailable; a stored choice is kept, but does not hold back the stereo microphone |
| Voice settings | `autoGainControl` | done | |
| Voice settings | `noiseSuppressionBackendPrefV1` | done | Partial: only RNNoise and none run; the other backends fall back to RNNoise (spec Q4, #91) |
| Voice settings | `stereoMicrophonePrefV1` | done | |
| Voice settings | Microphone bitrate: the call channel's (`resolveVoiceChannelBitrate`: 64 kbit/s without one, else 8 kbit/s to the guild's maximum), joined with and changed live on `CHANNEL_UPDATE` by setting the sender's `maxBitrate` (`refreshMicrophonePublishSettings`); stereo capture from 64 kbit/s (`sendsStereoMicrophone`) | done | #1561: `flaxative_core::voice::mic_bitrate`; `VoiceCommand::Connect { max_bitrate }` and `SetMicrophoneBitrate` (`voice/connection.rs` `sync_mic_bitrate`: the call's channel only, also a guild's new maximum and a move); `flaxative-voice` `LiveKitRoom::set_mic_bitrate` through the patched SDK's `LocalAudioTrack::update_sender_parameters`, no new publish, applied again after a full reconnect; info log `voice: microphone bitrate <n> kbit/s`. Tests `tests/voice_connection.rs`, `flaxative-voice` `tests/session.rs`, `apps/flaxative/tests/voice_bitrate_runtime.rs` (devserver) and `voice_livekit.rs` `a_saved_channel_bitrate_reaches_the_real_microphone_sender`. #1562: the stereo decision (`voice::settings::sends_stereo`) also publishes the microphone in two channels (`forceStereo`): `VoiceCommand::Connect { stereo }` and `SetMicrophoneStereo` (`sync_mic_publish`, on the setting and on the bitrate crossing 64 kbit/s), `LiveKitRoom::set_mic_stereo` republishes with the patched SDK's `stereo` option, keeping mute and bitrate; listeners read `TF_STEREO` tracks in two channels. Tests `voice_connection.rs` `the_microphone_goes_out_in_stereo_when_captured_in_stereo`, `livekit_interop.rs` `a_stereo_microphone_arrives_in_stereo`, `voice_livekit.rs` `a_stereo_microphone_reaches_a_listener_in_stereo` |
| Voice settings | `voiceProcessingMode` (voice / studio / custom) | done | |
| Voice settings | `voiceProcessingModeByDeviceLabel` | later (20) | one profile for every device; the parity remainder (Settings spec §4.2, #1243) (#142) |
| Voice settings | `vadThreshold`, `vadAutoSensitivity` | done | with the mic test's gate indicator |
| Voice settings | Mic test threshold mark (Flaxative addition, asked by Charles 2026-11-27) | done | deliberate difference: the original's `useMicTest` runs the test with `gateEnabled: false` (no gate, whatever the transmit mode) and its meter has no threshold. Here the test loops the microphone through the call's chain and gate, so below the threshold nothing comes back, and the meter shows the gate's input level with a thin mark at its opening threshold on the same scale (the slider's, live, test running or not; or the automatic one the engine follows the room with, while the test runs, noted "Automatic"); a click or drag on the meter sets a hand-set threshold. With push-to-talk the test plays everything, as the original's (the key is the call's mute, not part of the chain) |
| Voice settings | Mic test during a call (`MicTestSection.tsx`, `useMicTest.tsx`) | done | deliberate improvement (#1353): while the test runs, the call gets nothing from the microphone. The original's `useMicTest` opens a second `getUserMedia` stream for the loop and never touches the room, so the call's published microphone carries on and the channel hears the test. Here the engine plays the test and stops handing frames to the call (`flaxative-audio` `pump_capture`), and the store mutes the microphone track the way push-to-talk not held does (`Voice::mic_withheld`): the others are not told `self_mute`, the own speaking ring stays dark, the meter and gate indicator go on, the soundboard and the stream audio are untouched. Stop, closing the settings, another settings tab and logging out end the test, and the track gets back the mute, deafen and push-to-talk state of the call; a call joined during the test starts muted until it ends |
| Voice settings | `showVoiceConnectionAvatarStack` | later (2) | stored, no view reads it yet (#142) |
| Voice settings | `showVoiceConnectionIdPrefV2` | later (2) | the switch is on the page; no view reads it yet (#142) |
| Voice settings | `showConnectionVolumeControls` | later (2) | stored; see "Connection volume" above (#142) |
| Voice settings | `soundboardSoundsEnabled`, `soundboardVolume` | done | |
| Voice settings | `prioritizeSpeakingParticipants` | later (2) | stored, the grid does not reorder yet (#142) |
| Voice settings | Screen-share fields (resolution, frame rate, codecs, stream audio, bitrate, Linux audio capture, preview behaviour, encoder controls) | done | `flaxative_core::voice::VideoSettings` and `StreamAudioPrefs`, on Settings → Voice & video and Advanced → Media; item by item in `screenshare.md` |
| Voice settings | Camera fields (camera resolution and frame rate, mirror, show my own camera, backgrounds) | done | `VideoSettings` (Camera 5), Settings → Voice & video's camera group (Camera 15); item by item in `camera.md` (rows 17–20). Partial: backgrounds and blur are the parity remainder's (20, #1243; #993) |
| Voice settings | Transmit mode, push-to-talk key and release delay (`'Keybind'` store) | done | push-to-talk in the window and system-wide (Desktop shell 34; `docs/parity/shell.md` rows 64, 72–76; #89) |
| Voice settings | Voice keybind actions (toggle mute, deafen, soundboard, disconnect, answer/decline call, …) | done | `flaxative-core/src/shell/keybinds.rs`, Settings → Keybinds, in the window and system-wide (Desktop shell 11, 34–36; `docs/parity/shell.md` rows 63–70, 79). "Toggle camera" (Camera 17). Partial: the reserved actions (switch voice channel, priority push-to-talk) (#938); recorded combos are not kept across restarts yet (#925) |
| Voice settings | Self mute and deaf persistence (`'LocalVoiceState'`) | done | |
| Voice settings | New-device alerts (`NewDeviceMonitoring.suppressAlerts`) | later (2) | the engine lists devices but nothing alerts on a new one (#142) |
| Voice settings | Entrance sound picker (Settings → Voice & video) | later (2) | entrance sounds play; upload, rename, delete and selection run end to end against the devserver (Text chat 55, 57, 61: `apps/flaxative/tests/voice_runtime.rs`); the section that chooses one is Text chat 60, not merged yet, so the section still says so (#142) |
