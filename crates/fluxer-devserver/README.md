# fluxer-devserver


## What it does

A development and test-only server that answers like a Fluxer instance from the scrubbed fixtures under `fixtures/`, so the whole client can run end to end with no credentials and no live instance (Foundation spec §3.5). One loopback port serves both sides:

- REST: `GET /api/.well-known/fluxer` (the fixture, with every endpoint rewritten to this server), `POST /api/v1/auth/login` (`demo` / `demo` signs in; `mfa` / `demo` answers the MFA fixture), `POST /api/v1/auth/login/mfa/totp` (code `000000`), `POST /api/v1/auth/register` (see Registration below), `POST /api/v1/auth/logout` (204; that token's session ends and its gateway connections are cut, every other session goes on), `GET /api/v1/users/@me` (and `PATCH`, see Desktop shell below), `GET /api/v1/users/{id}/profile` (from `fixtures/rest/user_profile*.json`, shaped like the server's answer: the member and its per-guild profile only with a `guild_id` of a guild the user is in, the mutuals only when asked for and never on one's own, `404 UNKNOWN_USER` for anyone else; ada has a still banner and a per-guild banner, the signed-in user an animated banner, relay only colours), `POST /api/v1/users/@me/channels` (the DM of `READY`, or a new one announced with `CHANNEL_CREATE`), `GET /api/v1/channels/{id}/messages` (`limit`, `before`, `after`, `around`; newest first), `POST /api/v1/channels/{id}/messages` (echoes the request `nonce`; see Text chat below), `POST .../typing` and `POST .../messages/{id}/ack` (204), the text chat endpoints and the voice endpoints below. Anything else is a 404 with the API's `{code, message}` error body; every route but discovery, login and registration needs the session's token (the demo token until a password change or the end of every session, see User settings below) as the raw `Authorization` value.
- Gateway at `/gateway`, speaking the real protocol: HELLO (41250 ms) → IDENTIFY → READY from `fixtures/gateway/ready.json`, heartbeats acknowledged, `compress=zstd-stream` when the query asks for it (plain JSON text frames otherwise). A wrong token is closed with 4004; a session ends with its connection, so RESUME is answered with INVALID_SESSION `false`, except after a resumable drop (below). After READY it plays the scenario's timeline, and every message sent over REST comes back as a `MESSAGE_CREATE`. READY carries the live voice states of each guild.
- Member lists, as the real server serves them: READY (and every timeline `GUILD_CREATE`) carries only the signed-in user's own member and no guild presences. The fixtures' other members and presences are what an op 14 with `member_list_channels` is answered with: a `GUILD_MEMBER_LIST_UPDATE` with the requested ranges, laid out like the server's (hoisted roles, `online`, `offline`; by display name without case, then id), offline presences without a user; the `offline` group and its rows are left out when it has more than 1,000 members (`[member_list] offline_threshold`, the server's `OFFLINE_RENDER_THRESHOLD`). The ranges follow the server's rules (#195): the first 10 valid ones (`start <= end <= 100,000`, at most 100 rows) are sorted, merged and cut into 100s, and replace the session's ranges (none unsubscribes); the answer is nothing when they equal the ranges held or each lies inside one, else the new ranges minus those held. With `[member_list] coalesce_ms` (0, off, by default) requests are coalesced as the server's `guild_subscription_handler.erl` does: the leading one is answered at once and opens the window, later ones are merged into the union (past 10 ranges, the newer request's), subscribed at the window's end (per session here, per guild on the server). `server.member_list_requests()` lists every op 14 member list request received: guild, channel and ranges as received. A timeline `PRESENCE_UPDATE` of a member of the subscribed list's guild resends the session its ranges, unless the member is hidden (offline above the threshold) before and after. Simplifications: every member is in every channel's list, `sync` is not answered with `GUILD_SYNC`, and the presences of a timeline `GUILD_CREATE` count from when it is played.
- Reconnects (#706), driven by `server.gateway()` (`GatewayControl`): `drop_connections(resumable)` cuts every connection without a close frame, as a network drop does. With `resumable` the sessions are kept (until resumed or the next drop without `resumable`; the real server keeps one for 60 s): a `RESUME` naming one (each `READY` has its own `session_id`) gets the dispatches it missed, then `RESUMED`, and the session goes on with its timeline, subscriptions and member list where it was. As on the real server, the member list updates of the time away are not replayed, and the same ranges subscribed again are answered with nothing. Without `resumable` the sessions end and a `RESUME` gets INVALID_SESSION `false`. `set_member_status(user, status)` changes a member's status as their own client would: every connected session subscribed to a list of their guild is sent it again, and later sessions start from it. `live_connections()`, `identifies()`, `identifies_received()` (held ones included) and `resumes()` say what the clients did. `hold_ready(true)` holds the `READY` of every `IDENTIFY` until `hold_ready(false)`, as a slow server would (a client's accounts must not wait for each other: multi-instance plan, Task 18).

The signed-in user is the `user` of `ready.json` on both sides (login answer, `/users/@me`, author of sent messages); the token is the one in `fixtures/rest/login_ok.json`. Sessions are per token: a scenario may add more logins (personas, below), each with its own token. After a persona's first login (which answers its fixture token), every password login (and its two-factor step) starts a new session with a new token, as on the server, so a late `POST /auth/logout` of an earlier session leaves it signed in (#1547).

### Scenarios

`fixtures/scenarios/<name>.toml` describes a session:

```toml
# ready = "ready.json"               # the READY fixture in fixtures/gateway

[[messages]]                         # a generated channel history
channel_id = "1554245923565993984"
count = 120
last_id = "1554250000000000001"      # id of the newest message; older ids are derived from it
# interval_ms = 90000                # time between two messages
# contents = ["...", "..."]          # texts, in rotation (default: a built-in list)

[[event]]                            # a dispatch sent after READY
after_ms = 500
t = "MESSAGE_CREATE"
fixture = "message_create.json"      # file in fixtures/gateway; its `d` is sent
```

`extends = "<scenario>"` starts from another scenario: its tables are merged under this file's, key by key (`textchat_presigned.toml` is `textchat.toml` with `presigned = true`).

Fixtures are loaded and checked against the `fluxer-proto` types when the server starts, so a broken fixture is a start-up error, not a client-side surprise. A `MESSAGE_CREATE` of the timeline joins its channel's history when it is played. `basic.toml` is the default: 2 guilds and 6 channels once its `GUILD_CREATE` has arrived, 120 messages in `#general`, one typing burst followed by a message, one presence change; it plays in 3.5 s. `long_history.toml` is `basic` with 6,000 messages in `#general`, a minute apart (#97: scrolling back through 5,000+ messages).

### Registration

`POST /api/v1/auth/register` (#1349) answers as the fork's server (`AuthRegistration.ts`) does, by the scenario's `[registration]` table (without one, the fixture's open instance):

```toml
[registration]
mode = "open"                          # "open" (default), "approval" or "closed"
# admin_registration_urls_enabled = true
# registration_url_codes = ["…"]       # admin registration link codes a closed instance takes
# collect_date_of_birth = false         # app_public.registration.collect_date_of_birth
# refuse = "errors/register_invalid.json"  # every form is refused with this 400 body
```

The table is written into the discovery document. An open instance signs any form in as the demo user (the login's answer, `entry: null`), so the client goes on to `READY` as after a login; `approval` answers `rest/register_pending.json`; `closed` answers 403 `REGISTRATION_CLOSED` (`errors/registration_closed.json`), unless the form's `registration_url_code` is one of `registration_url_codes` (an admin's registration link, #1550; signed in as on an open instance), any other code 400 `REGISTRATION_URL_INVALID` (`errors/registration_url_invalid.json`; `registration_closed` takes `devserver-admin-link`); `refuse` answers that `INVALID_FORM_BODY` (it must name fields). A body that is not a JSON object is a 400. The scenarios `registration` (open, asks for the date of birth), `registration_refused` (the e-mail address in use, the password too common), `registration_under_age` (asks for the date of birth and refuses every one as under the minimum age, `errors/register_under_age.json`, which blocks registration on the machine for a day, #1352), `registration_closed` and `registration_approval` are `basic` with each.

`POST /api/v1/auth/recover`, `GET /api/v1/auth/reset/{token}` and `POST /api/v1/auth/reset` (#1350, `recovery.rs`) answer as the fork's `AuthRecoveryKit.ts` and `AuthPassword.ts` do, by the scenario's `[recovery]` table:

```toml
[recovery]
account_identity = "username"   # "username" (default) or "email": features.account_identity
# emails_enabled = false        # features.emails_enabled
# reset_link = "valid"          # "valid" (default) or "expired"
```

The recovery key is the demo account's kit's (`[settings] recovery_kit = true`; `RECOVERY_KEY`), for the login `demo` (a session) or `mfa` (the MFA challenge, completed by the code `000000`); a wrong key, an unknown login or no kit all answer "Invalid username or recovery key." on `recovery_key`; a password under 8 characters or `COMMON_PASSWORD` is refused on `password`; an email instance answers `USERNAME_SIGN_IN_ONLY`. Success replaces the kit, ends the demo persona's sessions and answers the login's answer with `recovery_key` and `recovery_kit_created_at`; for `mfa`, as on the server, nothing changes until `POST /auth/login/mfa/totp` accepts the code, and only if the kit is still the one the key opened (else the ticket is deleted: `INVALID_RECOVERY_KEY`, then `SESSION_TIMEOUT`). A wrong code is `INVALID_CODE` on `code`. `RESET_TOKEN` (a session) and `RESET_TOKEN_MFA` (the MFA challenge) work once each, unless the link is expired; without a `[recovery]` table no token is valid. No captcha is asked for. The scenarios `forgot_password` (username instance, a kit, a valid link), `forgot_password_expired` and `forgot_password_email` (an email instance that sends email) are `basic` with each.

`POST /api/v1/auth/username-suggestions` and `GET /api/v1/auth/username-availability` (#1351, `username_helpers.rs`): one suggestion made from the display name (its letters and digits in lower case, other runs as one underscore); the availability only where people sign in with a username (scenario `registration_usernames`), the scenario's users' names (the demo user's too) taken, else 400.

`POST /api/v1/auth/forgot` (#1461, `forgot.rs`) asks for the reset email on an email instance: a 204 whatever the address (no email goes anywhere), `INVALID_FORM_BODY` on `email` for what is no address or one at `nomail.invalid` (a domain that cannot receive mail), 429 past five requests for one address in 30 minutes, and 400 `USERNAME_SIGN_IN_ONLY` on a username instance.

### Sign in with your browser

The desktop hand-off (#1534, `handoff.rs`) answers as the server's `DesktopHandoffService.ts`: `POST /api/v1/auth/handoff/initiate` (no token: a 12-character code of the server's alphabet written `XXXXXX-XXXXXX`, `expires_at` 5 minutes on, a poll secret, `return_method` `code`), `POST /api/v1/auth/handoff/{code}/status` with `{poll_secret}` (`pending`, `denied`, `expired`, or `completed` with the session, handed out once; a wrong secret reads `pending`, as on the server) and `DELETE /api/v1/auth/handoff/{code}` with `{poll_secret}` (204; a wrong secret is `INVALID_HANDOFF_CODE`). The browser's side, as the web app calls it: `POST /api/v1/auth/handoff/complete` with the browser's session token and `{code, user_id, return_method}` (204; the app gets that persona's login answer with a session of its own; another user's id is 401, `deep_link` and a used or unknown code 400) and `POST /api/v1/auth/handoff/{code}/deny` (204). `GET /login?handoff=1&code=…` is a bare page with "Sign in" and "Deny" that call those as the first persona, so a person can approve by hand. The login `passkey` (`PASSKEY_LOGIN`, password `demo`) answers a second-factor challenge whose only method is `webauthn`. The scenario `browser_signin` (`basic`) starts at the login screen.

### Voice

Every scenario answers op 4 (voice state update) like the real gateway, with no media server behind it:

- A join is answered with a `VOICE_STATE_UPDATE` (to every session; the member attached for a guild channel, `version` 0) and then a `VOICE_SERVER_UPDATE` (only to the session that asked) with `endpoint` `fake://room`, `token` `dev` and a new `connection_id`. The same op 4 with that `connection_id` changes flags (state update only) or moves (state and server update). A leave, or the end of the gateway session, sends the state with `channel_id: null`. A channel that does not exist, one that is not a voice channel or DM, and an unknown `connection_id` are answered with a gateway error (op 12): `VOICE_CHANNEL_NOT_FOUND`, `VOICE_INVALID_CHANNEL_TYPE`, `VOICE_CONNECTION_NOT_FOUND`.
- Joining a DM (`guild_id: null`) joins its call: `CALL_CREATE`, or `CALL_UPDATE` (the user stops ringing) when one exists.
- REST, all behind the demo token: `GET /soundboard-default-sounds`, `GET|POST /guilds/{id}/soundboard-sounds`, `PATCH|DELETE /guilds/{id}/soundboard-sounds/{id}` (each echoed as `GUILD_SOUNDBOARD_SOUND_*`), `POST /channels/{id}/send-soundboard-sound` (only into a voice channel the user is in; `VOICE_CHANNEL_EFFECT_SEND` to everyone; 10 per 10 s, then 429 with `retry-after`), `GET|POST /users/@me/entrance-sounds` (201; the ninth is 400 `ENTRANCE_SOUND_QUOTA_REACHED`), `PATCH|DELETE /users/@me/entrance-sounds/{id}` (a delete clears the selections that named it), `PUT /users/@me/entrance-sound-selections` (204; the scope is checked), the `limits` of the discovery document with `feature_voice_entrance_sounds` on, `POST /voice/channels/{id}/entrance-sound` (`ENTRANCE_SOUND_PLAY`), `GET /channels/{id}/call` (DMs only), `POST /channels/{id}/call/{ring,stop-ringing,end}` (`CALL_CREATE` / `CALL_UPDATE` / `CALL_DELETE`), `GET /channels/{id}/rtc-regions` (`rest/rtc_regions.json`).
- `GET /media/{file}` (no token, like the CDN) serves the clips of `fixtures/media` that the scenario's sounds use, and the audio of sounds uploaded while it runs. Every sound URL points there.

### Images

`GET /media/{path}` also answers the media proxy's image paths, with pictures drawn in code (`images.rs`; small, reproducible, nothing downloaded): `avatars/{user}/{hash}.webp`, `icons/{id}/{hash}.webp`, `banners/{id}/{hash}.webp` and `guilds/{guild}/users/{user}/{avatars,banners}/{hash}.webp`. As on the real proxy, an `a_` hash asked for with `animated=true` (or without the parameter) is an animated WebP (4 frames, 250 ms each, looping), and anything else a still one; `size` is ignored. Any hash of the right shape gets a picture, whether or not a fixture names it. The fixtures give the signed-in user an animated avatar, ada a still one, bob none, the "Forked" guild an animated icon and a banner, the second guild a still icon (synthetic hashes). `images::asset_frames(path, animated)` gives the frames themselves (the UI's screenshot tests use it), `images::animated_webp(frames, delay_ms)` writes an animated WebP (the `image` crate cannot), `images::still_webp(image)` a still one. On a server with member cosmetics, `nameplates/{id}/{hash}.webp` and `cosmetic-fonts/…` are served too (see Member cosmetics).

The `[voice]` table of a scenario adds the rest; `voice.toml` (`fixtures/gateway/voice_ready.json`: two voice channels, four members in voice, one muted, one deafened, one on two devices) is the full example:

```toml
[voice]
endpoint = "fake://room"             # VOICE_SERVER_UPDATE (these are the defaults)
token = "dev"
soundboard = "unadvertised"          # see "Soundboard or not" below
default_sounds_failures = 0          # the first N default-sound lists answer 502

[[voice.sound]]                      # a soundboard sound; without guild_id a default sound
sound_id = "1554260000000000101"
guild_id = "1554245914976059392"
name = "airhorn"
file = "blip.wav"                    # in fixtures/media
# volume, emoji_id, emoji_name, user_id, duration_ms

[[voice.entrance_sound]]             # the signed-in user's entrance-sound library
id = "1554261000000000201"
name = "ta-da"
hash = "5d41402abc4b2a76b9719d911017c592"
file = "tada.wav"
scopes = ["global", "guild:1554245914976059392"]

[[voice.step]]                       # a scripted step
name = "airhorn"                     # optional: tests trigger it by name
after_ms = 4200                      # optional: played that long after the server's first READY
# every_ms = 5000                    # optional: then again this often (at least 100 ms) until the
#                                    # server stops; a turn whose user is not in voice is skipped
kind = "effect_send"
user_id = "1554240000000000002"
sound_id = "1554260000000000101"
```

Step kinds (`VoiceStep`): `speak` (`user_id`, `connection_id`, `speaking` = true; no dispatch, subscribers only), `mute` (`user_id`, `connection_id`, `self_mute` = true, `self_deaf` = false), `join` (`user_id`, `channel_id`, `connection_id`, `self_mute`, `self_deaf`), `leave` (`user_id`, `connection_id`), `effect_send` and `entrance_sound` (`user_id`, `channel_id`, `sound_id`), `call_create` (`channel_id` of a DM, `user_id` of the caller; the caller joins the DM with a connection of her own, whose `VOICE_STATE_UPDATE` comes first, and a `CALL_CREATE` rings everyone else; a connection she has elsewhere stays), and the screen-share steps below. A missing `connection_id` is the user's first connection, a missing `channel_id` the channel they are in.

### Screen share

Every scenario answers op 4 the way the gateway does for screen shares (spec §3.2):

- `viewer_stream_keys`: left out keeps the connection's list (a new connection starts with none), `null` clears it, a list replaces it, anything else is `VOICE_INVALID_STATE`. Each key must be a three-part key of the op 4's channel and scope (`<guild>:<channel>:<connection>` in a guild, `dm:<channel>:<connection>` in a DM) naming a connection that is in that channel; otherwise the **whole op 4** is refused, with `VOICE_CONNECTION_NOT_FOUND` for a connection that does not exist and `VOICE_INVALID_STATE` for everything else, and nothing changes. A move to another channel checks the keys against the target channel like any op 4 (a bad one refuses the move) and then starts with no keys.
- `self_stream` and `self_video` are forced off without STREAM in the channel (owner, `@everyone` and the member's roles, `ADMINISTRATOR`, then the channel's overwrites, as the fork's `computePermissions`).
- Previews, behind the demo token: `GET /streams/{key}/preview` (the latest JPEG, `Cache-Control: no-store`, or 404), `POST /streams/{key}/preview/upload-url` (`{upload_url, method: "PUT", content_type: "image/jpeg", expires_at, expires_in: 86400, max_bytes: 1000000}`; the URL is `PUT /stream-previews/{token}` on this server, without a token, valid a day) and `POST /streams/{key}/preview` (`thumbnail` base64, 204). Uploads need a three-part key (`INVALID_STREAM_KEY_FORMAT`) of the body's `channel_id` (`STREAM_KEY_CHANNEL_MISMATCH`), STREAM there (403 `MISSING_PERMISSIONS`) and the key's connection to be the signed-in user's in that channel (403 `ACCESS_DENIED`). The body must be a JPEG (`FF D8 FF`) and, when a content type is given, it must name JPEG: stricter than the API, which takes either, so that a client sending anything else is caught (400 `PREVIEW_MUST_BE_JPEG`); at most 1 000 000 bytes (400 `FILE_SIZE_TOO_LARGE`). The latest upload wins. `[[voice.preview]]` (`stream_key`, `file`: a JPEG in `fixtures/media`) serves a preview from the start.
- Steps: `start_stream` (`user_id`, `connection_id`: `self_stream` on and the streamer's own key added to its `viewer_stream_keys`, as the original client does; `VoiceScriptError::NoStreamPermission` without STREAM), `stop_stream` (`user_id`, `connection_id`: off, own key removed), `viewer_join` and `viewer_leave` (`user_id`, `connection_id` of the viewer, `streamer_id`, `streamer_connection_id`: the stream's key added to or removed from the viewer's list; both must be in the same channel), `revoke_stream_permission` (`channel_id` of a guild voice channel: `@everyone` loses STREAM there, a `CHANNEL_UPDATE`, then a `VOICE_STATE_UPDATE` with `self_stream` and `self_video` off for every connection there that was sharing and no longer may, the signed-in user's included).
- `VoiceScript::streams()` lists the screen shares going on (`LiveStream`: user, channel, connection, key, viewer count, and the LiveKit `identity()` `user_<user>_<connection>`); after any step it is what the fake room follows, one test-pattern `screen_share` track (and a `screen_share_audio` tone) per remote stream.

#### Soundboard or not (#1407)

The soundboard is the fork server's feature; an upstream Fluxer server has none of its routes. `[voice] soundboard` says what this server is, for the client's three ways of telling:

- `"unadvertised"` (the default, as the fork server today, so `--devserver` runs take the path real users take): the routes served, the key removed from the discovery document; the client probes `GET /soundboard-default-sounds`. Scenario `soundboard_unadvertised` says it explicitly.
- `"advertised"`: `features.soundboard: true` (the key `fixtures/rest/well_known.json` has, which the UI tests read directly), the routes served. Scenario `soundboard_advertised`.
- `"advertised_off"`: `features.soundboard: false`, the routes not served. Scenario `soundboard_advertised_off`.
- `"missing"`: an upstream server: no key, and `/soundboard-default-sounds`, `/guilds/{id}/soundboard-sounds[/{id}]` and `/channels/{id}/send-soundboard-sound` answer 404 `{"code": "NOT_FOUND", ...}` as any unknown route (upstream's `AppNotFoundHandler`). Entrance sounds stay (upstream has them). Scenario `soundboard_missing`.

Each world of a `DevWorlds` reads `[voice] soundboard` from its own scenario, so one world can have the soundboard and the other not (`multi_soundboard`, below).

`default_sounds_failures = N`: the first N `GET /soundboard-default-sounds` answer 502 with no body, as the edge proxy does while the API restarts. Scenario `soundboard_flaky` (N = 3, every try of the client's probe at READY) shows the client finding the soundboard on joining voice.

`soundboard.toml` extends the voice scenario and replaces its steps with repeated sounds (`every_ms`): ada's airhorn (📯) from 3 s on and grace's fanfare (Forked's custom emoji, sent by id with `emoji_name: null` as the server does) from 4.5 s on, every 5 s; hedy's default quack (🦆) from 6 s on, every 10 s, and her party (Forked's animated emoji `partyhorn`, a four-frame animated WebP with `animated=true`; #1525) from 11 s on, every 10 s. It lists the voice scenario's sounds and event again (an array replaces the one it extends), with a `GUILD_EMOJIS_UPDATE` at 200 ms that gives Forked the party's emoji, so READY stays the voice scenario's: an `[[event]]` `GUILD_EMOJIS_UPDATE` makes its emoji the guild's for the server too (served, and animated when they are). Joining Hangout at any time shows the emoji of a played sound over the tiles and after the names in the sidebar. `cargo run -p flaxative -- --devserver soundboard` plays it.

`soundboard_long.toml` extends the voice scenario with a 10 s airhorn and a 10 s entrance sound (`media/ten_seconds.ogg`, a 330 Hz Vorbis tone made by `tools/ffmpeg/make-fixtures.sh`), charlie without an entrance sound of his own and three steps on request only (`airhorn`, `relay-joins`, `relay-entrance`): the clips are long enough for a test to hear leaving the call cut them short (#1161).

`screenshare.toml` (`fixtures/gateway/screenshare_ready.json`) is the example: the voice scenario's guild owned by relay, so the signed-in user (a Moderator) is bound by the overwrites; `@everyone` has SPEAK and STREAM except in Gaming, whose overwrite denies STREAM; in Hangout ada streams (`self_stream`, her own key in her list) and grace and hedy watch her; Gaming has linus on two devices; ada's key has a bundled preview (`fixtures/media/stream_preview.jpg`). Its named steps: `ada-stops-stream`, `ada-starts-stream`, `relay-joins`, `relay-watches-ada`, `relay-stops-watching`, `linus-starts-stream` (refused: no STREAM in Gaming) and `hangout-loses-stream`. `cargo run -p flaxative -- --devserver screenshare` plays it.

`stream_sounds.toml` (#1527) extends the screen-share scenario for the stream sounds: ada's stream in Hangout stops at 6 s and starts again at 9 s, both every 6 s, so that joining Hangout at any time hears "User starts streaming" and "User stops streaming"; `relay-joins`, `relay-starts-stream` and `relay-leaves` play on request (a streamer who leaves plays the leave sound alone). `cargo run -p flaxative -- --devserver stream_sounds` plays it.

`voice_devices.toml` (#1539) extends the voice scenario with the signed-in user already in voice on other devices (no session of the client's: `session_id` absent): right after READY charlie joins Hangout on `charlie-phone` and Gaming on `charlie-laptop` and `charlie-tablet` (muted), so a click on Hangout asks "Voice connection confirmation" with one other device and Gaming with two; op 4 with no channel and one of those connection ids ends it, as the gateway does for any connection of the same user. `phone-leaves` and `phone-returns` play on request (the phone hanging up while the question is open). The voice scenario's own steps are replaced: nobody speaks. `cargo run -p flaxative -- --devserver voice_devices` plays it.

### Camera

Every scenario answers op 4 the way the gateway does for cameras (Camera spec §3 rows 27–30). No camera is involved: the devserver only moves `self_video` flags.

- `self_video` is forced off without STREAM in a guild channel (as `self_stream`, `voice_utils.erl:45-49`); a DM call needs no permission.
- An op 4 asking for `self_video: true` in a guild voice channel is refused whole with `VOICE_CAMERA_USER_LIMIT` when the distinct users with a camera on there, the asking user added, would be more than 25 (`check_camera_user_limit`, `guild_voice_connection_util.erl:106-126`). The check reads what the op 4 asks for, before STREAM strips it; each user counts once, so the same user's second device turning its camera on is not a new user. DM calls are not limited, as on the gateway.
- While any camera is on in a channel, its user limit is at most 25 (no limit: 25), for joins and moves into it (`effective_user_limit`, `guild_voice_permissions.erl:188-192`); this is checked before the camera limit, as the gateway does.
- Steps: `start_camera` (`user_id`, `connection_id`: `self_video` on; `VoiceScriptError::NoStreamPermission` without STREAM, `VoiceScriptError::CameraUserLimit` for a 26th camera user), `stop_camera` (`user_id`, `connection_id`: off), `fill_cameras` (`channel_id` of a guild voice channel, `count` = 25, `camera` = true: the made-up members an earlier fill brought into the channel leave, then made-up members `guestNN` join, one connection each, until `count` users other than the signed-in user are in it, with `camera` counting only those with a camera on and joining with it on; `count = 0` only clears; scripted members are not held to the user limit), and `revoke_stream_permission` of the screen share (it clears `self_video` too, the signed-in user's included, as the gateway's permission sync does).
- `VoiceScript::cameras()` lists the cameras that are on (`LiveCamera`: user, guild, channel, connection, and the LiveKit `identity()`); after any step it is what the fake room follows, one test-pattern `camera` track per remote camera.

`camera.toml` (`fixtures/gateway/camera_ready.json`) is the example: the screen-share scenario's guild and permissions (Gaming denies STREAM to `@everyone`); in Hangout ada has her camera on, grace streams (her own key in her list) and has her camera on, hedy has neither; Gaming has linus on two devices; the DM with ada is there for a call. Its named steps: `ada-camera-off`, `ada-camera-on`, `hedy-camera-on`, `linus-camera-on` (refused: no STREAM in Gaming), `fill-hangout-cameras` (25 other camera users: the signed-in user's next camera there is refused), `crowd-hangout` (26 other users, without cameras: more than 25 participants), `clear-hangout`, `hangout-loses-stream` and `ada-calls`. `cargo run -p flaxative -- --devserver camera` plays it.

### Capture card

A scenario can declare the devices of the client's machine, which the server does not serve but the client gives its fakes when it runs the scenario with them (`--devserver <scenario>` and no backends of a test's own): `[[voice.video_device]]` (`id`, `name`, `modes`: the fake cameras' mode list, `webcam` by default, or `capture_card`, `capture_card_mjpeg_1080p60`, `capture_card_usb3`, `capture_card_1080p30`), which replace the fake cameras' own, and `[[voice.audio_input]]` (`id`, `name`, `tones`: `[[left Hz, peak], [right Hz, peak]]` for a stereo input with a tone per side, a capture card's sound; none for a microphone), added to the virtual sound host's. Ids are unique per kind and a tone must be a sound (1 Hz–20 kHz, peak 0–1), or the scenario does not load. `VoiceScript::local_devices()` returns them (`LocalDevices`, empty for a scenario without any).

`capture-card.toml` extends `camera.toml` (its guild, members and `[voice]` endpoint) for the Capture card plan (#183): the video devices "USB Video" (a USB 3 card, `capture_card_usb3`, id `/dev/v4l/by-id/usb-Fake_USB_Video_0001-video-index0`) and "Integrated Camera"; the inputs "Digital Audio Interface (USB Video)" (440 Hz left, 880 Hz right; its PipeWire id carries the card's USB serial, so that pairing finds it) and "USB Microphone"; and a watcher, hedy in Hangout, with the steps `hedy-watches-charlie` and `hedy-stops-watching` (the signed-in user's stream key in and out of her `viewer_stream_keys`, once he streams in Hangout). `cargo run -p flaxative -- --devserver capture-card` plays it; `apps/flaxative/tests/voice_livekit.rs` streams the same card to a second session on a local LiveKit server.

### Overlay

Two step kinds serve the in-game overlay's acceptance run (Overlay spec §8, plan Task 12), on any scenario:

- `together` (`steps`: `[[voice.step.steps]]` tables of any kind): plays its steps at once, in order, as when many members change in one go; subscribers get each step resolved, not the group, and the first step that cannot be played stops the rest.
- `media_connection` (`connected`): the signed-in user's media connection drops (`false`) or returns (`true`). Nothing is sent on the gateway (media does not travel there, as for `speak`): only subscribers see it, for a fake room to start and finish a reconnect (the `--devserver` runtime's fake room does not follow it yet: a test holding the room's control calls `start_reconnect` and `finish_reconnect` when it sees the step). `VoiceScriptError::NotInVoice` when the signed-in user is in no channel. The gateway's own drop is `server.gateway().drop_connections(..)` (above).

`overlay.toml` (`fixtures/gateway/overlay_ready.json`) is the example: the camera scenario's guild with Hangout holding 13 made-up members without avatars, more than the overlay's 10 rows with the signed-in user: ada on camera, grace streaming (her own key in her list), hedy deafened, Juniper and Kestrel muted, Marlowe server-muted (on the state and its member, as the gateway sets both), Odette, Quill, Rosalind, Zephyr, a long name ("Bartholomew Featherstonehaugh-Winterbottom the Third"), a right-to-left one ("نور الهدى") and one with an emoji ("Pixel 🎮"); Gaming empty; the DM with ada for a call; linus and relay in no channel. Its named steps, all on request: `ada-speaks`, `ada-stops`, `zephyr-speaks` and `zephyr-stops` (a member beyond the tenth row), `linus-joins` and `linus-leaves`, `six-leave` and `six-return` (six members without marks leave together, then come back on the same connections), `connection-drops` and `connection-returns` (`media_connection`), and `ada-calls`. `cargo run -p flaxative -- --devserver overlay` plays it.

### Text chat

Every scenario serves the text chat endpoints (Text chat spec §12), validated and echoed as the fork's API does (`chat.rs` cites the services); the `[textchat]` table adds content. `textchat.toml` (`fixtures/gateway/textchat_ready.json`, `fixtures/textchat/history.json`; `cargo run -p flaxative -- --devserver textchat`) is the full example: the "Forked" guild, owned by ada, with a still and an animated custom emoji, two stickers and the `threads` key (READY lists only the active threads the user joined); a read-only #announcements (@everyone may not send, react or attach); the DM with ada and the group DM "Weekend plans"; friends, an incoming request and a block. The signed-in user is a Moderator. #general has 60 messages of chatter, then image mosaics of 1 to 10 pictures (alt text, a spoiler), a video, an audio clip, files, an expired attachment, every embed type, both stickers, a forward, a reply and a reply to a deleted message, the pin and join system messages, reactions, a thread starter and messages to search for. The history file's messages are copied from the server-shaped fixtures of Text chat 1–3; `https://fluxer.forked.io/media/` and `https://media.example.invalid/` in fixtures are rewritten to this server.

Channel types (Text chat spec §18.6; `textchat/{channel_types,forum_posts,media_posts}.json`): the forum #ideas (guidelines in `topic`, REQUIRE_TAG, four tags of which one is moderated, a default reaction) with 30 posts (one pinned, three the user follows with unread messages, 19 other active ones, 7 archived; starters with and without pictures), the media channel #gallery (HIDE_MEDIA_DOWNLOAD_OPTIONS, 8 posts of pictures and clips), the announcement channel #releases (one published and one unpublished message of the user's) and its thread, the link channel "Docs" (`url` on an untrusted host), the voice channel "Hangout" with messages, the private thread "Moderators only" and the user's personal notes (id equal to the user's). Threads the user did not join, and the forum posts, arrive with op 14's `THREAD_LIST_SYNC` or the REST lists.

```toml
[textchat]
history = "textchat/history.json"    # under fixtures/: {"messages": [...]}, oldest first
presigned = false                    # true: presigned uploads, and the discovery feature says so
voice_message_limit = 2              # optional: max_voice_message_duration in the discovery limits (server default 1200)
upload_failures = 1                  # optional: refuse the first N presigned PUTs and the first N multipart sends with a 503
saved = ["<message id>", ...]        # bookmarks, newest first
memes = "rest/memes.json"            # saved media (user_id becomes the signed-in user)
gifs_featured = "rest/gifs_featured.json"
gifs_search = "rest/gifs_search.json"
unfurl_delay_ms = 1000
threads = ["textchat/channel_types.json"]  # under fixtures/: {"threads", "messages", "thread_members": {thread: [user]}}
thread_search = true                 # false: GET .../threads/search is a 404 (textchat_no_thread_search.toml)

[textchat.slowmode]                  # optional: rate_limit_per_user of guild channels in READY, by id
"1554245923565993984" = 60

[[textchat.step]]                    # what other members do; ChatScript::trigger(name)
name = "reaction-burst"
after_ms = 5000                      # optional: played that long after the first READY
kind = "reactions"                   # several users: one MESSAGE_REACTION_ADD_MANY; one user: MESSAGE_REACTION_ADD
channel_id = "..."
message_id = "..."
user_ids = ["...", "..."]
emoji = "🚀"                         # or "name:id" of a custom emoji
# kind = "message": channel_id, user_id, content (a MESSAGE_CREATE)
```

What is served, all behind the demo token:

- Messages: `POST /channels/{id}/messages` as JSON or `multipart/form-data` (`payload_json` and `files[n]`; the legacy `file`/`fileN` too), with replies (`referenced_message`, the target's author mentioned unless `allowed_mentions.replied_user` is false), forwards (`message_snapshots`), stickers, saved media (`favorite_meme_id`), `flags` masked to SUPPRESS_EMBEDS | SUPPRESS_NOTIFICATIONS | VOICE_MESSAGE, mentions read from `<@id>`/`<@&id>`. Refused like the server: an empty message (`CANNOT_SEND_EMPTY_MESSAGE`), more than 2000 UTF-16 units (`INVALID_FORM_BODY` / `CONTENT_EXCEEDS_MAX_LENGTH`), a file index past 10 (`FILE_INDEX_EXCEEDS_MAXIMUM`), more than 10 attachments (`TOO_MANY_FILES`), a file over 25 MiB (`FILE_SIZE_TOO_LARGE`), no SEND_MESSAGES or ATTACH_FILES (`MISSING_PERMISSIONS`); the `limits` of the discovery document's `default` rule override these values. The echo is a `MESSAGE_CREATE` with `guild_id` and the author's `member` (without `user`). A message with an `http(s)` link (and no SUPPRESS_EMBEDS) gets a link embed `unfurl_delay_ms` later, sent as `MESSAGE_UPDATE` with the whole message. `PATCH .../messages/{id}` (the author; others may only change `flags`, with MANAGE_MESSAGES: `CANNOT_EDIT_OTHER_USER_MESSAGE`; system messages `CANNOT_MODIFY_SYSTEM_WEBHOOK`), `DELETE .../messages/{id}` (the author or MANAGE_MESSAGES; `MESSAGE_DELETE`), `DELETE .../messages/{id}/attachments/{id}`.
- Uploads: `POST /channels/{id}/attachments` answers `upload_mode: "singlepart"` up to 10 MiB and `"multipart"` above (parts sized as the server sizes them, 10 MiB at least) with URLs `PUT /uploads/{token}` on this server; that `PUT` takes no token and refuses one that has an `Authorization` header (as storage does), answers an `ETag`; `POST /channels/{id}/attachments/complete` joins the parts. A send naming an `upload_filename` that is not stored (a multipart upload not completed) is `INVALID_FORM_BODY`. Without `presigned = true` the presign and complete calls are 403 `FEATURE_TEMPORARILY_DISABLED`, as on the fork instance. `POST /attachments/refresh-urls` re-signs each of this server's attachment URLs (`/media/attachments/...`: a fresh `ex` a day ahead, `is` now, `hm=devserver`) and answers the others unchanged.
- Voice messages (sub-project 15): `.m4a` is `audio/mp4` and `.aac` `audio/aac` (`content_type_of`); an attachment's `duration` and `waveform` are echoed on both upload paths; a message with the `VOICE_MESSAGE` flag (8192) follows the server's rules in its order (`MessageValidationService.ts:230-293`, `AttachmentProcessingService.ts:318-324`): no content, embeds, saved media or stickers, exactly one attachment, a non-empty `waveform`, a `duration` at most `max_voice_message_duration` (the discovery document's default rule, else 1200), an `audio/*` file; each refusal is `INVALID_FORM_BODY` with the server's code, path and English text. Scenarios `voice_messages`, `voice_messages_presigned`, `voice_messages_limit` (2 s), `voice_messages_flaky` (presigned, the first four `PUT`s and the first four multipart sends answer 503), `voice_messages_slow_upload` (presigned, each `PUT` answers after 3 s: `[textchat] upload_delay_ms`) and `voice_messages_slowmode` (#general at 60 s); tests `tests/voice_messages.rs`.
- Reactions: `PUT|DELETE .../reactions/{emoji}/@me` (`MESSAGE_REACTION_ADD|REMOVE`), `DELETE .../reactions/{emoji}/{user}`, `DELETE .../reactions/{emoji}` (`MESSAGE_REACTION_REMOVE_EMOJI`), `DELETE .../reactions` (`MESSAGE_REACTION_REMOVE_ALL`), the last three with MANAGE_MESSAGES; `GET .../reactions/{emoji}/users?limit=&after=` (`{items, has_more, next_after}`). The first reaction of an emoji needs ADD_REACTIONS, at most 30 distinct emoji (`MAX_REACTIONS`); a custom emoji must be one of the scenario's, a Unicode one look like an emoji (`NOT_A_VALID_UNICODE_EMOJI`). Reactions of the fixtures name only a count: the users behind it are the signed-in user (`me`) and then the scenario's users by id.
- Pins: `GET /channels/{id}/messages/pins?limit=&before=` (`{items: [{message, pinned_at}], has_more}`), `PUT /channels/{id}/pins/{message}` (PIN_MESSAGES; only DEFAULT and REPLY messages) sends `CHANNEL_PINS_UPDATE`, the type 6 system message and `MESSAGE_UPDATE`, in that order; `DELETE` the first and the last; `POST /channels/{id}/pins/ack` (`CHANNEL_PINS_ACK`).
- Search: `POST /search/messages` answers HTTP 200 `{"indexing": true}` to the first search of a set of channels (`channel_id`, else `context_channel_id`, else everything), then a case-insensitive substring search of `content` (with `author_id` and `pinned` filters), newest first, paged by `hits_per_page` and `page`.
- Bookmarks and mentions: `GET|POST /users/@me/saved-messages`, `DELETE /users/@me/saved-messages/{id}` (`SAVED_MESSAGE_CREATE|DELETE`); `GET /channels/{id}/messages/{id}`, with `saved` when asked `?with_saved=true`; `GET /users/@me/mentions` (the messages that mention the user, or everyone unless `everyone=false`), `DELETE /users/@me/mentions/{id}` (`RECENT_MENTION_DELETE`).
- Preload: `POST /users/@me/preload-messages {channels}` (at most 100, else `INVALID_FORM_BODY`) answers the newest message of each of the user's DMs and group DMs asked for (`null` without one, `null` for a channel that does not exist), leaving out other channels, as the fork (#1259); with personas, a DM the signed-in persona does not see is left out too.
- DMs: `POST /users/@me/channels {recipients}` creates a group DM (friends only, `NOT_FRIENDS_WITH_USER`; `CHANNEL_CREATE`); `PUT|DELETE /channels/{id}/recipients/{user}` (`CHANNEL_RECIPIENT_ADD|REMOVE` and the RECIPIENT_ADD/REMOVE system message; only the owner removes others); `PATCH /channels/{id}` of a group DM (`name`, `icon` as a `data:` URI or `null`; `CHANNEL_UPDATE` and the name or icon system message); `DELETE /channels/{id}` closes a DM or leaves a group DM (`CHANNEL_DELETE`); `GET /users/@me/relationships`.
- Settings: `GET|PATCH /users/@me/settings` (the fields sent replace the stored ones, `afk_timeout` checked as below; `USER_SETTINGS_UPDATE` with the whole settings; later `READY`s carry them).
- Expressions and saved media: `GET /guilds/{id}/emojis|stickers`; `GET /users/@me/memes`, `POST /channels/{c}/messages/{m}/memes` (from `attachment_id` or `embed_index`; 201, `FAVORITE_MEME_CREATE`), `DELETE /users/@me/memes/{id}` (`FAVORITE_MEME_DELETE`); `GET /gifs/featured|trending|search|suggest` from the fixtures, `POST /gifs/register-share` (204).
- Threads: `POST /channels/{c}/messages/{m}/threads` (the thread takes the message's id; `THREAD_CREATE`, the message's `MESSAGE_UPDATE` with `thread`, the THREAD_CREATED system message), `POST /channels/{c}/threads`, `GET /guilds/{id}/threads/active`, `PUT|DELETE /channels/{id}/thread-members/@me` (`THREAD_MEMBER_UPDATE`, `THREAD_MEMBERS_UPDATE`). Thread messages are a channel's like any other; permissions are the parent's.
- Channel types (`forums.rs`, `search.rs`): `GET /channels/{id}` (a thread without the user's `member`); `POST /channels/{forum}/threads` for a forum or media channel, JSON or multipart (`payload_json` + `files[n]`), validated like `ForumTagRules.ts` (unknown tag `UNKNOWN_FORUM_TAG`, a moderated one only with MANAGE_THREADS, `FORUM_TAG_REQUIRED` with REQUIRE_TAG, at most 5 tags, a 1–100 character title, an empty starter `CANNOT_SEND_EMPTY_MESSAGE`; 201 with `message`), the starter's id equal to the post's, `THREAD_CREATE` (`newly_created`) then `MESSAGE_CREATE`; messages of a forum, media, link or category channel are `INVALID_CHANNEL_TYPE`. `GET /channels/{parent}/threads/search` (202 `SEARCH_INDEX_NOT_READY` on the first search of a channel, then name, `tag` with `tag_setting`, `archived`, `sort_by`, `sort_order`, `limit` 1–25 and `offset`; `members`, `has_more`, `total_results`, posts' `first_messages` and `member_ids_preview`); `POST /channels/{forum}/post-data` (owner member and starter per id, 1–100 ids); `GET .../threads/archived/public|private` and `GET .../users/@me/threads/archived/private` (newest archived first, `before`, `limit` 2–100); `PATCH /channels/{thread}` (`THREAD_UPDATE`; one pinned post per forum) and `DELETE` (`THREAD_DELETE`); `GET /channels/{thread}/thread-members`, `GET|PUT|DELETE .../thread-members/{user}` (`THREAD_MEMBERS_UPDATE`), `PATCH .../thread-members/@me/settings` (`THREAD_MEMBER_UPDATE`, 204 when unchanged); `POST .../messages/{m}/crosspost` (announcement channels only, once: `MESSAGE_UPDATE` with CROSSPOSTED, a copy in each following channel), `GET .../messages/{m}/crosspost-source`, `POST /channels/{announcement}/followers` (a text channel, MANAGE_WEBHOOKS; the `CHANNEL_FOLLOW_ADD` notice "{community} #{channel}" in the target); `POST /channels/{notes}/messages/purge` (only the user's own notes; `MESSAGE_DELETE_BULK`). Every thread and forum route answers the API's 404 `NOT_FOUND` without `X-Fluxer-Features: channel_threads` or on a DM, and threads, forums and media channels are `UNKNOWN_CHANNEL` to such a client. On the gateway, op 14 `threads: true` is answered with a `THREAD_LIST_SYNC` of every active thread of a thread-enabled guild, `thread_member_lists` with a `THREAD_MEMBER_LIST_UPDATE` per thread (at most 10), and op 28 with `FORUM_UNREADS` (`missing` for a post never read, else the messages after the ack, at most 25).
- Media, without a token: `/emoji/{codepoints}.svg` (the static CDN's Twemoji path) and `/media/emoji/{codepoints}.svg` draw an SVG; `/media/emojis/{id}.webp` and `/media/stickers/{id}.webp` draw a WebP, animated when the expression is and `animated=true` is asked (an animated sticker comes as the proxy sends one whose original is a GIF: a GIF whose later frames are only the rectangle that changed, `images::optimised_gif`; #1513); `/media/attachments/{channel}/{id}/{name}` serves an uploaded file as it was sent, and otherwise the video fixture `fixtures/media/clip_h264_aac.mp4` for a video name (`.mp4`, `.webm`, `.mov`), the audio file of `fixtures/media` with the attachment's name (Daily use 25: `three_minutes.ogg`, a 440 Hz tone in Ogg Opus, 3 min, 129 KB, made by `tools/ffmpeg/make-fixtures.sh`), a picture of the attachment's size (longest side 480 px, encoded as its extension says), a one-second tone for other audio (WAV) and filler bytes of the named type for anything else; `/media/external/...` serves the GIFV fixture `fixtures/media/gifv_h264.mp4` for a video name and draws other proxied embed media the same way. Every `/media/` answer honours `Range` as the media proxy does (`media_response` of `fluxer_media_proxy/src/server/response/mod.rs`, parsing of `fluxer_common/src/http_range.rs`): `Accept-Ranges: bytes`, `206` with `Content-Range: bytes a-b/size` for a range (open-ended and suffix ones too), `416` with `bytes */size` for one past the end, the whole file for one that does not parse. An attachment URL with an `ex` in the past (hex Unix seconds) gets the proxy's `404` ("This content is no longer available.", `server/attachment_signature.rs`) until `refresh-urls` re-signs it. In `textchat.toml` the video attachment `composer.mp4` and the Tenor GIFV embed's `party.mp4` play from these fixtures (made by `tools/ffmpeg/make-fixtures.sh`: 320x180 H.264 + AAC stereo, 2 s, 24 KB; 240x136 H.264 without sound, 2 s, 13 KB).

Not modelled: rate limits of the chat endpoints, slowmode, guild channel settings (`PATCH /channels/{id}` of a guild channel is 403), forum tag management and auto-archiving; presences in `THREAD_MEMBER_LIST_UPDATE` are online for the user and offline for everyone else.

Not served (404): every other endpoint Foundation, text chat, daily use and server administration do not use.

### Daily use

Every scenario serves the daily-use endpoints (Daily use spec §9), validated and echoed as the fork's API does (`social.rs`, `guild_settings.rs`, `presence.rs`, `invites.rs`, `reports.rs` and `profiles.rs` cite the services); the `[dailyuse]` table adds content. `dailyuse.toml` (`fixtures/gateway/dailyuse_ready.json`, `fixtures/dailyuse/{history,big_guild,lounge_guild,profile_grace,report_flow}.json`; `cargo run -p flaxative -- --devserver dailyuse`) extends the text chat scenario:

- READY's `user_guild_settings`: in "Forked", #releases muted, the category "Quiet corner" muted until two minutes after the server starts, the category "Archive" collapsed, #gallery on "Only mentions"; in DMs (`guild_id: null`) the group DM muted. Relationships of all four types: ada, grace and linus friends, mallory blocked, hedy an incoming request, nova (`nova#0042`) an outgoing one. The voice channel "Small room" (`user_limit = 2`) holds grace and linus; #announcements is read-only. #general has three invite links (`forked` valid, `oldparty` unknown, `w33kend` a group DM, pointing at this server's invite endpoint), a message of linus mentioning the user, and messages of mallory.
- "Big", 300 members, not selected. A guild of more than 250 members is passive for a session until an op 14 says `active: true` for it (`false` makes it passive again): the session gets none of its messages and typing (unless a message mentions the user), but every `passive_interval_ms` (30 s, as the gateway) a member of each large guild posts and every session for which it is passive gets a `PASSIVE_UPDATES` with the channels whose last message changed since its previous one (the first names them all).
- `PATCH /users/@me/guilds/{guild_id}/settings` and `/users/@me/guilds/@me/settings` (DMs): scalars partial, `channel_overrides` replacing the whole map (`null` clears it; an override needs `collapsed`, `message_notifications`, `muted`; stored `flags` survive a client that does not send them), a new row starting from the server's defaults, `version` bumped; the whole object comes back and goes out as `USER_GUILD_SETTINGS_UPDATE`, and later READYs carry it.
- Presence: op 3 is recorded and the presence (op 3's status and flags, the settings' `status` and `custom_status`) is published to a *watcher*, a friend's session, as a `PRESENCE_UPDATE` of the user's own id when it changes, never twice the same; invisible shows as `offline` without a custom status. `PATCH /users/@me/settings` of `status` or `custom_status` republishes it (and sends `USER_SETTINGS_UPDATE` as before). The user's own sessions get no `PRESENCE_UPDATE` of their own. With personas (`[[persona]]`), each persona's presence also reaches the sessions of the other personas, one `PRESENCE_UPDATE` with `guild_id` per guild they share (the first persona's is in every guild of the world), and resends the receiving session's member list when the persona has a row there (#1512); a persona's own op 3s and IDENTIFY `presence` make its presence (shaped as the user's, `activities` with game activity on), not the first persona's. Not modelled for personas: going offline when their last session ends, and the presence of a persona in a later session's READY.
- Relationships: `POST /users/@me/relationships {username, discriminator}` (`DISCRIMINATOR_REQUIRED` without a discriminator, `NO_USERS_WITH_FLUXERTAG_EXIST` for an unknown tag such as `nova#9999`, `ALREADY_FRIENDS`), `POST …/{id}` (an outgoing request; to an incoming request it accepts; `CANNOT_SEND_FRIEND_REQUEST_TO_SELF`, `FRIEND_REQUEST_BLOCKED` for a bot, `CANNOT_SEND_FRIEND_REQUEST_TO_BLOCKED_USER`), `PUT …/{id}` (accept an incoming request, opening the DM; `{type: 2}` blocks, ending a friendship or request), `DELETE …/{id}` (204), `PATCH …/{id} {nickname}` (friends only); `UNKNOWN_USER` (404) when there is nothing to act on. The user's side is dispatched: `RELATIONSHIP_ADD|UPDATE` with the relationship, `RELATIONSHIP_REMOVE` with `{id}`. Nobody answers a request. A relationship event of the scenario's timeline (`RELATIONSHIP_ADD|UPDATE|REMOVE`) updates the list when the gateway plays it, so a scripted request can be accepted or ignored.
- `POST /read-states/ack` (1 to 100 entries): the read states after the write (`read_states`), one `MESSAGE_ACK` each, and later READYs carry them. With `legacy_ack = true` (`dailyuse_legacy_ack.toml`) it is a 404, so a client falls back to `POST /read-states/ack-bulk` (1 to 100 `{channel_id, message_id}`, 204, served either way, applied as automatic acks) and `POST /channels/{id}/messages/{id}/ack`.
- `PUT|DELETE /users/@me/channels/{id}/pin` (DMs and group DMs only; `USER_PINNED_DMS_UPDATE` with the pinned ids; later READYs carry them).
- Invites (`[[dailyuse.invite]]`; `forked` to #general of Forked, `w33kend` to the group DM, `lounge` to "Lounge", a guild of `dailyuse/lounge_guild.json` the user is not in): `GET /invites/{code}` without a token (`UNKNOWN_INVITE`, 404, for `oldparty` or any other code, an expired or used-up one); `POST /invites/{code}` `{}` gives the invite back, and joins what the user is not in yet: a guild arrives as `GUILD_CREATE` (READY-shaped, with only the user's member), a group DM left earlier as `CHANNEL_CREATE`. `POST /channels/{id}/invites` (`max_age` 0–604800, `max_uses` 0–100, `temporary`, `unique`; `CREATE_INSTANT_INVITE`, which Forked's Moderators role has; a matching invite of the user is reused unless `unique`) answers the invite with its metadata, `GET /channels/{id}/invites` lists them, newest first.
- `POST /guilds {name, icon?}` (1–100 characters, a `data:image/…;base64,` icon): the categories "Text channels" and "Voice channels", #general (the system channel) and the voice channel "General"; `GuildResponse`, then `GUILD_CREATE`. `DELETE /users/@me/guilds/{id}` (204, `GUILD_DELETE {id}`, the user's voice connections there end; the owner gets `CANNOT_LEAVE_GUILD_AS_OWNER`); `DELETE /channels/{id}` of a group DM leaves it (`CHANNEL_DELETE`). Joined and created guilds are in later READYs, left ones are not. Voice in joined or created guilds is not simulated.
- `POST /guilds/{id}/channels` (#663, `guild_channels.rs`): `MANAGE_CHANNELS` in the guild (the owner and `ADMINISTRATOR` have it; in Forked the user does not: 403 `MISSING_PERMISSIONS`), the name normalised as the server does (a text, announcement, forum or media channel's lower case with dashes), `parent_id` a category of the guild, a link channel's URL, at most 500 channels per guild and 50 per category; the channel answers and goes out as `CHANNEL_CREATE`, and later READYs list it. Voice in a new voice channel is not simulated.
- `PATCH /guilds/{id}/members/{id}` with `mute`, `deaf`, `channel_id` (`null` disconnects) and `connection_id`: the user's MUTE_MEMBERS, DEAFEN_MEMBERS and MOVE_MEMBERS are checked (Forked's Moderators role has them), then each connection changed goes out as `VOICE_STATE_UPDATE`; the member comes back. `USER_NOT_IN_VOICE` (400) for a member without a voice connection there (ada), `UNKNOWN_MEMBER` (404), `CHANNEL_MUST_BE_VOICE`. Op 4 into a channel with `user_limit` other users ("Small room") is refused with op 12 `VOICE_CHANNEL_FULL`.
- Reports: `GET /reports/flows/message?surface=in_app` without a token answers `report_flow` (other targets: 400); `POST /reports/flows/message/submissions` walks the steps as the server does (`INVALID_REPORT_FLOW_ANSWERS` 400, `REPORT_FLOW_OUTDATED` 409 for a bad walk of another revision; a good walk of another revision is accepted) and `POST /reports/message {channel_id, message_id, category}` files a legacy report; both answer `ReportResponse` (`pending`) and keep the body for `DevServer::reports`.
- Profiles: Grace's has badges, mutual friends and guilds, `timezone_offset` and connected accounts. Notes: `GET /users/@me/notes`, `GET|PUT /users/@me/notes/{id}` (204, `USER_NOTE_UPDATE {id, note}`, `""` when cleared), starting from `rest/user_notes.json`.
- Attachment delete and saved memes (`DELETE /channels/{id}/messages/{id}/attachments/{id}`, `/users/@me/memes`) are the text chat endpoints.

```toml
[dailyuse]
history = "dailyuse/history.json"    # under fixtures/: {"messages": [...]}, oldest first
guilds = ["dailyuse/big_guild.json"] # under fixtures/: {"guild", "users", "presences", "read_states",
                                     # "user_guild_settings" (optional, added when READY has the key)}
passive_interval_ms = 30000
legacy_ack = false
profiles = ["dailyuse/profile_grace.json"] # under fixtures/: UserProfileResponse, replacing rest/'s
notes = "rest/user_notes.json"       # under fixtures/: the answer of GET /users/@me/notes
report_flow = "dailyuse/report_flow.json" # under fixtures/: ReportFlowResponse

[[dailyuse.expiring_mute]]           # a timed mute of READY's user_guild_settings ends this
guild_id = "1554245914976059392"     # long after the server starts
channel_id = "1554245919271026689"
after_ms = 120000

[[dailyuse.invite]]                  # an invite known from the start
code = "lounge"
channel_id = "1554245923565994010"   # a guild channel or group DM of READY, or of `guild`
inviter_id = "1554240000000000002"   # optional
guild = "dailyuse/lounge_guild.json" # optional: a guild the user is not in, joined by accepting
# max_age (seconds after the server starts, 0 never), max_uses (0 no limit), temporary
```

### Template import (#1533)

`templates.rs`: `GET /_templates/{code}`, the devserver's stand-in for the Discord template address (`TEMPLATE_PATH`; `--devserver` points the client's lookup here): `flaxdemo` serves `fixtures/templates/study_group.json`, `flaxhostile` a generated hostile document (`hostile_template()`), `flaxdanger` the demo with powerful permissions for everyone and an administrator role (`dangerous_template()`), `flaxpartial` and `flaxrefused` the demo under the source names `PARTIAL_NAME` and `REFUSED_NAME`, `flaxhuge` a body past 4 MiB, `flaxslow` a 429 with `Retry-After: 30`, `flaxbroken` a 200 that is not JSON, `flaxmoved` a 302 elsewhere, `flaxdown` a 503, anything else the 404 of an unknown template. `POST /guilds` with a `template` builds the community as the fork's `buildTemplateEntities` does (list limits, name lengths and repeated ids refuse it with `GUILD_TEMPLATE_INVALID`; `@everyone` from the role named so or id `0`; stage as voice; parents only on categories; role overwrites only; the system channel; `general` when no text channel came), builds only half the channels of `PARTIAL_NAME` and refuses `REFUSED_NAME`. Tests: `tests/templates.rs`; end to end in `apps/flaxative/tests/template_import_e2e.rs`.

### Server administration

Every scenario serves the community and role endpoints (Server administration spec §3.3, §3.4, §9), validated and answered as the fork's API does (`admin.rs` cites the services; `permissions.rs` holds the server's permission and hierarchy checks); the `[serveradmin]` table adds content. `serveradmin.toml` (`fixtures/gateway/serveradmin_ready.json`; `cargo run -p flaxative -- --devserver serveradmin`) extends the daily-use scenario: the user owns "Forked", whose roles are Admins (3, `ADMINISTRATOR`, held by grace) > Moderators (2, the user's) > Helpers (1) > Members (1) > @everyone, Helpers and Members sharing a position so that the lower id (Helpers) is the higher role; the community settings are set (system channel #general with join messages suppressed, AFK channel "Hangout" after 15 minutes, verification LOW, content filter for members without roles, default notifications "Only mentions", features `ANIMATED_ICON` and `BANNER`). `serveradmin/members.json` brings Forked to 40 members (a bot among them, and rowdy, timed out for an hour from when the server starts). `serveradmin_moderator.toml` (`serveradmin_moderator_ready.json`) is the same guild owned by ada, the user holding Moderators (`KICK_MEMBERS`, `BAN_MEMBERS`, `MODERATE_MEMBERS`, `MANAGE_ROLES`, `MANAGE_CHANNELS`, `MANAGE_NICKNAMES`, not `MANAGE_GUILD`) under grace's Admins.

- `PATCH /guilds/{id}`: `MANAGE_GUILD`; the body's limits as the schema's (`name` 1–100 characters after normalisation, `afk_timeout` 60–3600, the levels' ranges, `content_warning_text` at most 200; a range or type error is `INVALID_FORMAT`, as the API's error map makes it); `features` is the whole list (adding one outside the seven toggleable ones is `GUILD_FEATURE_NOT_TOGGLEABLE`, leaving out one that is not toggleable keeps it); the AFK channel must be a voice channel of the guild, the system channel a text or announcement one; banner and splash images need `BANNER` / `INVITE_SPLASH`; an `mfa_level` change goes through the identity check first, then only the owner may make it, and only with 2FA on the account (`MUST_ENABLE_2FA_BEFORE_REQUIRING_FOR_MODS`). The whole guild (`GuildResponse`) answers and goes out as `GUILD_UPDATE`.
- `POST /guilds/{id}/roles` (`name` required; position 1, @everyone's permissions when none are given, `MAX_GUILD_ROLES` at `max_roles`), `PATCH /guilds/{id}/roles/{role}` (only the fields sent; @everyone keeps its name, hoist and mentionable), `DELETE /guilds/{id}/roles/{role}` (204; the role leaves its members; @everyone and unknown roles are `UNKNOWN_ROLE`), with `GUILD_ROLE_CREATE {guild_id, role}`, `GUILD_ROLE_UPDATE {guild_id, role}`, `GUILD_ROLE_DELETE {guild_id, role_id}`. `PATCH /guilds/{id}/roles` `[{id, position}]` (204) reorders as `updateRolePositionsByList` does: @everyone is `CANNOT_REORDER_EVERYONE_ROLE`, an unknown id `INVALID_ROLE_ID`, roles the user cannot manage keep their place, every role is renumbered from the top and `GUILD_ROLE_UPDATE_BULK` carries only the roles whose position changed (none: no event).
- Refusals as the server's: `MANAGE_ROLES` for every role endpoint; a non-owner can edit or delete only roles below their highest role (higher position, or the same position and a lower id), cannot move one that is not below it, and cannot grant a permission they lack; all `MISSING_PERMISSIONS` (403). The owner is never refused.
- With `lock_next_reorder = true` (or `AdminScript::lock_next_reorder`) the next reorder is refused once as the server's lock refuses it: 423, `GENERAL_ERROR` (`ResourceLockedError`), `Retry-After: 2`.
- Another administrator's client (`[[serveradmin.step]]`): tests play a step by name (`AdminScript::trigger`); `serveradmin.toml` also plays its two (Helpers and Moderators swap, then #general and #announcements) 90 s and 100 s after the first `READY` and every 2 minutes after that, each swap undoing the previous one, so a client run against it sees `GUILD_ROLE_UPDATE_BULK` and `CHANNEL_UPDATE_BULK` without a test.
- Channels (`admin.rs`): `PATCH /channels/{id}` for a guild channel or category takes the fields of spec §3.6 with the schema's limits (`name` normalised as on creation unless the guild has `TEXT_CHANNEL_FLEXIBLE_NAMES`, `topic` 1–1024 or `null`, `rate_limit_per_user` 0–21600, `type` 0 ↔ 5, a link's `url`, a voice channel's `bitrate` 8000–384000 clamped to the guild's maximum, `user_limit` 0–99, `voice_connection_limit` 1–100, `rtc_region` one of `rest/rtc_regions.json` or `null` with `UPDATE_RTC_REGION`), `MANAGE_CHANNELS` in the channel; `permission_overwrites` replaces the whole list (`MANAGE_ROLES`; a non-owner cannot grant a bit they lack in the channel), and a category's new list reaches its channels that had its old one; `CHANNEL_UPDATE`. `PATCH /guilds/{id}/channels` (`MANAGE_CHANNELS`; 204) places each element as the server's planner does (`parent_id`, `preceding_sibling_id`, or `position` among the siblings; a category moves with its channels; the voice-below-text rule; 50 channels per category, `MAX_CATEGORY_CHANNELS`; `lock_permissions` copies the category's overrides) and renumbers every channel from 1: `CHANNEL_UPDATE_BULK` carries all of them. `DELETE /channels/{id}` (204): a category's channels lose their parent first (a `CHANNEL_UPDATE` each), the channel's invites go, then `CHANNEL_DELETE`. `GET /channels/{id}/follower-stats` counts the channels following it.
- Members and bans (`moderation.rs`): `PATCH /guilds/{id}/members/{user}` and `…/@me` with `nick` (1–32; `CHANGE_NICKNAME` for oneself, `MANAGE_NICKNAMES` for others), `roles` (the whole list) or `communication_disabled_until` / `timeout_reason` (`MODERATE_MEMBERS`; never oneself or an administrator; at most 365 days, `TIMEOUT_CANNOT_EXCEED_365_DAYS`) → `GUILD_MEMBER_UPDATE` and the member with its user; a body with only voice fields keeps the voice behaviour above. `PUT` / `DELETE …/members/{user}/roles/{role}` (204, `GUILD_MEMBER_UPDATE`). `DELETE /guilds/{id}/members/{user}` kicks (`KICK_MEMBERS`; oneself or the owner is `UNKNOWN_MEMBER`; `GUILD_MEMBER_REMOVE`). `PUT /guilds/{id}/bans/{user}` (`BAN_MEMBERS`; `delete_message_seconds` 0–604800, `ban_duration_seconds` 0 or 60–63072000, `reason` ≤ 512) sends `GUILD_BAN_ADD` then, for a member, `GUILD_MEMBER_REMOVE`; `GET /guilds/{id}/bans` lists them (the guild of `members` starts with `bans`); `DELETE …/bans/{user}` sends `GUILD_BAN_REMOVE` or answers `USER_IS_NOT_BANNED`. Managing a member needs the target check: the owner manages everyone, nobody the owner or themselves, otherwise the user's highest role above the target's.
- Member search: `POST /guilds/{id}/members-search` (any of the members page's six permissions) matches the query against username, display name, nickname or id, filters by roles (all of them), join and account dates, bots and, with `MANAGE_GUILD`, how members joined (`supplemental` is `null` without it), sorts by join date either way and pages (`limit` 1–100). With `indexing_first = true` (or `AdminScript::index_members_first`) the first answer is `indexing: true` with no members.
- Invites: `GET /guilds/{id}/invites` (`MANAGE_GUILD`) lists `invites` and the guild's other invites, each code once; `DELETE /invites/{code}` (its inviter, else `MANAGE_GUILD`; 204) sends `INVITE_DELETE {code, channel_id, guild_id}`.
- The identity check (`sudo.rs`): `POST /guilds/{id}/delete`, `POST /guilds/{id}/transfer-ownership` and an `mfa_level` change answer 403 `SUDO_MODE_REQUIRED` (`has_mfa`, `methods`) without a valid `X-Fluxer-Sudo-Mode-JWT` or verification fields; a wrong `password` (or, with `account_has_2fa`, a wrong `mfa_code` with `mfa_method: "totp"`) is 400 `INVALID_FORM_BODY` on that field; the scenario's `password` (or `totp_code`) passes and the answer carries the header, a token valid for five minutes that later requests can send instead. Unlike the real server, which issues the token after a password only to accounts that can hold one, every success here gets one. Delete (owner only) sends `GUILD_DELETE` and later `READY`s lack the guild; transfer (owner only, to a member who is not a bot: `UNKNOWN_MEMBER`, `CANNOT_TRANSFER_OWNERSHIP_TO_BOT`) answers the guild and sends `GUILD_UPDATE` with the new `owner_id`.
- Every administration request the server accepts is recorded with its body and sudo header (`AdminScript::recorded`).
- Later `READY`s carry the settings, roles, channels (edited, moved, deleted) as they are. Not modelled: role icons beyond a stored hash, thread permission masking and protected thread bits in overrides. Once the administration routes change a guild's roles, members, owner or channels, its member lists (groups and each row's roles) and the chat and voice permission checks read them as they are now, as channel creation and administration do (#723); a guild they never changed is read from the fixtures, as before. A list a session already subscribed is not resent by such a change; its next update shows it.

```toml
[serveradmin]
members = "serveradmin/members.json" # under fixtures/: {"guild_id", "users", "members", "supplemental"}
bans = "serveradmin/bans.json"       # under fixtures/: GuildBan list the bans list starts from
invites = "serveradmin/invites.json" # under fixtures/: the guild invites it starts from
max_roles = 250                      # MAX_GUILD_ROLES
lock_next_reorder = false
indexing_first = false               # the first member search answers indexing: true
password = "demo"                    # answers the identity check (default DEMO_PASSWORD)
totp_code = "000000"                 # answers it with 2FA (default MFA_CODE)
account_has_2fa = false              # the identity check asks for the code, not the password;
                                     # READY's user has mfa_enabled and TOTP then

[[serveradmin.timeout]]              # a member timed out from the start
guild_id = "1554245914976059392"
user_id = "1554240000000000102"
after_ms = 3600000                   # the timeout ends this long after the server starts

[[serveradmin.step]]                 # another administrator's client; AdminScript::trigger(name)
name = "other-client-reorders-roles"
kind = "swap_roles"                  # GUILD_ROLE_UPDATE_BULK with both roles
guild_id = "1554245914976059392"
role_ids = ["1554245932155928580", "1554245932155928576"]
after_ms = 90000                     # optional: also played this long after the first READY
every_ms = 120000                    # optional: then again this often (at least 100 ms)
# kind = "swap_channels": guild_id, channel_ids (CHANNEL_UPDATE_BULK with both channels)
```

### Desktop shell

Every scenario serves what the desktop shell syncs with the account (Desktop shell spec §5.4; `shell.rs` cites the server): `PATCH /users/@me/settings` refuses an `afk_timeout` that is not an integer from 60 to 600 (400 `INVALID_FORM_BODY`, `INVALID_FORMAT` on `afk_timeout`, as `UserSettingsUpdateRequest` and the API's error map do), and `PATCH /users/@me` takes `mention_flags` (0, 1, 2, 5 or 6, else `INVALID_FORMAT`), answers the private user and sends `USER_UPDATE` when it changed; the user has the whole value in `mention_reply_flags` and its two lowest bits in `mention_flags`, each left out at 0, as the server does since fluxerapp/fluxer PR 4643, and `GET /users/@me` and later `READY`s carry them. Message authors and members do not carry them. The profile members of `PATCH /users/@me` are served as below; the others (email, password, …) are ignored.

`shell.toml` (`cargo run -p flaxative -- --devserver shell`) extends the voice scenario for the shell's acceptance run: two communities (Forked, and Second Guild 300 ms after READY), the DM with ada, and Hangout with ada, grace and hedy. After READY, ada speaks from 0.8 s on for 1.5 s every 3 s (`ada-speaks`, `ada-stops`); at 1.5 s grace mentions the user in #general (`gateway/shell_mention.json`); at 2.5 s ada posts in #lounge of Second Guild without a mention (`shell_unread.json`); at 3.5 s hedy sends a friend request (`RELATIONSHIP_ADD` type 3, `shell_friend_request.json`); at 4.5 s ada calls the user in their DM (`ada-calls`, a `CALL_CREATE` ringing them). `grace-unmutes`, `grace-speaks` and `grace-stops` play on request. The invite `lounge` resolves to "Lounge" (`dailyuse/lounge_guild.json`), a community the user is not in, for the `fluxer://invite/lounge` link; `forked` lands in #general.

### Profile

Every scenario serves the profile members of `PATCH /users/@me` (Profile spec §5; `profile_edit.rs` cites the server): `username`, `global_name`, `pronouns`, `bio`, `accent_color`, `avatar` and `banner`, validated as the server's schema and services do (lengths in UTF-16 units after trimming, the reserved names, `null` removes, an empty value is refused, each refusal 400 `INVALID_FORM_BODY` with the server's code and English message). A changed username asks for the identity check (`sudo.rs`; the answer carries the token), counts against `username_changes_allowed` per three hours and is refused when another account holds it (a fixture user's name, or `taken_usernames`). Pictures go through the shared image helper of `admin.rs`: over `avatar_max_size` is `IMAGE_SIZE_EXCEEDS_LIMIT`, unreadable bytes `INVALID_IMAGE_FORMAT`, a GIF (read from the bytes) gets an `a_` hash and needs `animated_avatar`, any banner needs `banner`; avatar changes count against `avatar_changes_allowed` per thirty minutes, the bio, pronouns, accent colour and banner against 25. A request is applied whole or not at all; a change sends `USER_UPDATE` with the private user, and a change of the username, display name or avatar also `GUILD_MEMBER_UPDATE` in every community the user is in. `GET /users/@me`, the `user` of every later `READY`, `GET /users/{me}/profile` and the media routes (`avatars/{me}/{hash}.webp`, `banners/{me}/{hash}.webp`, served as uploaded) reflect the stored values until the server stops. Without `[profile]` the account has no grants and the server's defaults.

`POST /users/@me/profile-badges/preview` (#1569) answers the badges of the signed-in user's profile fixture (in `profile.toml` and the scenarios extending it, three: `dailyuse/profile_charlie.json`) as `own_badges`, each `hidden` when the request's `hidden_profile_badges` names it, and the others as `profile_badges`; nothing is stored, the four variants are checked as booleans and change no label. A body that is not an object, a key that is not a string or a variant that is not a boolean is 400 `INVALID_FORM_BODY`.

`profile.toml` (`cargo run -p flaxative -- --devserver profile`) extends the daily-use scenario with every grant; `profile_restricted.toml` has none, a 64 KiB picture limit, a 64-unit bio and two username and avatar changes. The limit document of discovery says what `[profile]` grants (`feature_animated_avatar`, `feature_animated_banner`, `max_bio_length`, `avatar_max_size` in the `default` rule).

```toml
[profile]
animated_avatar = true               # feature_animated_avatar: GIF avatars accepted
banner = true                        # feature_animated_banner: a banner accepted at all
avatar_max_size = 10485760           # bytes, avatars and banners
bio_max = 320                        # max_bio_length, UTF-16 units
taken_usernames = ["taken_name"]     # held by another account, beside the fixtures' users
username_changes_allowed = 5         # per three hours
avatar_changes_allowed = 25          # per thirty minutes
unique_usernames = true              # no tags: discovery's features.tag_style = "none"

[[profile.remote]]                   # a change made elsewhere; ProfileScript::trigger(name)
name = "other-device"
# user_id = "..."                    # another member (GUILD_MEMBER_UPDATE); without it the
#                                    # account's other session (USER_UPDATE, and
#                                    # GUILD_MEMBER_UPDATE when a public member changed)
set = { global_name = "Charlie (laptop)" }   # pictures as hashes
clear = ["pronouns"]                 # set to null
```

Not served: the content blocklist, the emoji rewriting of the bio, `PRESENCE_UPDATE` to friends, the derived avatar colour; the hash is the image helper's, not the server's MD5 prefix.

### Community profile

`PATCH /guilds/{g}/members/@me` with any of `nick`, `avatar`, `banner`, `bio`, `pronouns`, `accent_color` and `profile_flags` (and none of `roles`, `communication_disabled_until`, `timeout_reason`, which stay moderation's) is the community profile (#1092; `member_profile.rs` cites the server's `GuildMemberOperationsService.ts`), served in every scenario: the schema of `MyGuildMemberUpdateRequest` (`nick` 1–32, a blank one `null`; `bio` 1–320 and `pronouns` 1–40 UTF-16 units after trimming; `accent_color` up to `0xffffff`; `profile_flags` an int32, `1` "Don't show" the avatar, `2` the banner); a `nick` without `CHANGE_NICKNAME` dropped without an error, and `403 COMMUNICATION_DISABLED` while timed out; with any profile member, the account's refusals (`403 PROFILE_EMAIL_VERIFICATION_REQUIRED` for an unverified account and `UNCLAIMED_ACCOUNTS_CAN_ONLY_SET_EMAIL_VIA_TOKEN` on `profile` for an unclaimed one under the legacy limits, `403 ACCOUNT_LIMITED`); with `interaction_tier_enforced`, an unverified account's new avatar refused with `403 PROFILE_EMAIL_VERIFICATION_REQUIRED` and `null` taken; without per-community profiles (the server's default) `banner`, `bio` and `accent_color` dropped without an error, and `avatar` too with `drops_avatar` (a server older than fluxerapp/fluxer PR 4799); the avatar and the banner counted against 25 per thirty minutes per community each time they are sent, a changed bio, accent colour or pronouns likewise, past which the member's `*_CHANGED_TOO_MANY_TIMES`; pictures through the shared image helper (`a_` for a GIF; over `avatar_max_size` `IMAGE_SIZE_EXCEEDS_LIMIT`, unreadable bytes `INVALID_IMAGE_FORMAT`; a GIF avatar without the GIF avatar grant `ANIMATED_AVATARS_REQUIRE_PREMIUM`; no banner grant checked). A request is applied whole or not at all; the answer is the member with its full user (`profile_flags` left out when zero) and a change sends `GUILD_MEMBER_UPDATE`. `GET /users/{me}/profile?guild_id=` (`guild_member`, `guild_member_profile`) and the media routes `guilds/{g}/users/{me}/avatars/{hash}.webp` and `…/banners/{hash}.webp` (served as uploaded) reflect the stored values until the server stops. The member menu's `{nick}` takes the same path and answers as before.

`community_profile.toml` (`cargo run -p flaxative -- --devserver community_profile`) is the profile scenario with per-community profiles: in "Forked" the user may change their nickname, in "Big" they may not. `community_profile_off.toml` has no per-community profiles, and `community_profile_old.toml` is that on an older server, which drops the avatar too; `community_profile_unverified_enforced.toml` is an unverified account under the enforced interaction tier; `community_profile_restricted.toml` has no GIF avatar or banner grant and a 64 KiB picture limit; `community_profile_timed_out.toml` times the user out in Forked; `community_profile_unverified.toml` and `community_profile_limited.toml` lock the account. The limit document of discovery says `feature_per_guild_profiles` in the `default` rule.

```toml
[community_profile]
per_guild_profiles = true            # feature_per_guild_profiles
# drops_avatar = true                # an older server: without them, no avatar either
# interaction_tier_enforced = true   # discovery's features.interaction_tier
# account_tier = "unverified"        # "verified", "unverified" or "unclaimed" (READY's user too)
# account_limited = true             # account_limited (READY's user too)

[[community_profile.guild]]          # the user in one community of READY
guild_id = "1554245914976059392"
change_nickname = true               # true: @everyone gets CHANGE_NICKNAME; false: taken from
#                                    # @everyone and the user's roles
# timed_out = true                   # timed out for a day from the server's start
```

Not served: the content blocklist and moderation scan, `mention_flags` and the voice members on a profile patch, the member's new values in a later `READY`.

### User settings

`settings.toml` (Settings spec §5, §8, §9) is the profile scenario with the account routes behind it; they are served in every scenario, with the defaults below:

- `PATCH /users/@me/settings` merges what is sent, normalises `incoming_call_flags` and `group_dm_add_permission_flags` as the server does, and answers 409 `SYNCED_PREFERENCES_CONFLICT` to a `synced_preferences` write whose `synced_preferences_base_hash` is not the lowercase hex SHA-256 of the stored snapshot's bytes (zero bytes when there is none); `USER_SETTINGS_UPDATE` follows. `PUT /users/@me/settings/voice-activity-sharing` allows one change per 24 hours, dated in the user's `last_voice_activity_sharing_change_at`; otherwise `VOICE_ACTIVITY_SHARING_ON_COOLDOWN` on `share_voice_activity`, with no `retry_after`, as on the fork.
- Behind the identity check (`sudo.rs`; once the authenticator app is on, a code of its secret or a backup code answers it too): `POST /users/@me/password` (a new token and session hash; every session, the old token and the recovery kit end, the gateway connections are cut and the old token gets 4004), `POST /users/@me/recovery-kit` (and `GET`), `POST /auth/sessions/logout` (and `GET /auth/sessions`), `POST /users/@me/mfa/totp/{enable,disable}` (the code checked against the secret at the scenario's time: SHA-1, six digits, 30 s, one step either side; ten backup codes), `POST /users/@me/mfa/backup-codes`, `PATCH|DELETE /users/@me/mfa/webauthn/credentials/{id}` (and the `GET` list), `POST /users/@me/disable` (every session ends), `POST /users/@me/delete` (`USER_OWNS_GUILDS` while the user owns a community; an empty 204 as on the fork; every session ends), `POST /users/@me/messages/bulk-delete-mine` (202; the user's messages the filter selects are removed, one `MESSAGE_DELETE_BULK` per channel). Without the check: `GET /oauth2/@me/authorizations`, `POST .../revoke`, `POST /users/@me/harvest[/filtered]`, `GET /users/@me/harvest/latest`, `GET /users/@me/harvest/{id}[/download]`. Signing in again after every session ended answers a new token.
- `fluxer_devserver::totp_code(secret, unix_ms)` gives the code a test types.

```toml
[settings]
now = "2026-11-22T12:00:00.000Z"     # the scenario's clock; nothing reads the system's
recovery_kit = false                 # the account has a kit when the server starts
sessions = "rest/account/sessions.json"
passkeys = "rest/account/passkeys.json"
authorizations = "rest/account/authorizations.json"

[[settings.step]]                    # fired by name: DevServer::settings_script().trigger(..)
name = "other-device-theme"
set = { theme = "light" }            # another device's write (USER_SETTINGS_UPDATE)
# harvest = "processing"             # the newest export moves on: processing, completed, failed
# refuse_next_write = "message"      # the next settings write is a 400 INVALID_FORM_BODY
# advance_ms = 60000                 # the clock moves on
```

`settings_script()` also reads and moves the clock (`clock_ms`, `set_clock_ms`, `advance_clock`). No secret, code, key, password or token is logged; the state's `Debug` shows counts.

### Update feed

A fake of the auto-updater's channel feed (auto-update spec §3.2, §7), with no token needed, as the real feed (a public release download):

- `GET /_update/feed/{channel}.json`: a schema-1 manifest generated when asked, with the real size and SHA-256 of the fake asset (`fixtures/updates/fake-update.sh`, a small text file built into the server; it is never run). Both `linux-x86_64` (`appimage`) and `windows-x86_64` (`velopack`) name it. `stable.json` is always 404 (unpublished, as before the first promotion).
- `GET /_update/assets/{name}`: the asset under each name a manifest gives it, with `Accept-Ranges: bytes`, an `ETag`, one `Range` answered with `206` + `Content-Range` (`If-Range` with another validator gets the whole file, `200`), and `416` with `Content-Range: bytes */<size>` for a range it cannot serve. `GET /_update/notes/{version}` is the release's "What's new" page (one line of text).
- The scenario (`--update-scenario`, or `DevServer::update_feed().set_scenario(..)` while it runs) decides what `nightly.json` is: `newer` (default; `2026.0101.2` against the `2026.0101.1` the client fakes for its own build with `--devserver`), `newest` (`2026.0101.3`, a release published after `newer`'s, for the updater's "always the newest" rules), `same` (`2026.0101.1`), `bad-sha` (`2026.0101.2` with a SHA-256 that is not the asset's), `malformed` (a `200` that is not JSON), `none` (404).

Only the Linux-style flow (manifest, download, verify) is faked; Velopack's feed of the Windows installer is not (it needs a real install).

### Game activity

The `activities` of presence, as the server branch `feature/presence-activities` has them (game activity plan, Task 10; *spikes §1.4* in `docs/superpowers/research/2026-11-21-activity-spikes.md`). Off by default: every scenario without `[activity] presence_activities = true` is an unmodified server, which ignores the key on input, publishes no presence with it, advertises no flag and has no op 3 rate limit, exactly as before. On:

- The flag: `features.presence_activities: true` in the discovery document and `gateway_features: ["presence_activities"]` in READY.
- Input, per gateway session, from Identify's `presence` and from op 3: the key omitted keeps, `null` and `[]` clear; more than one entry, an entry that is not an object, a `type` that is not a non-negative integer, a `name` that is not a string or is empty or longer than 128 UTF-16 code units once U+202E and form feeds are removed and it is trimmed, or a `started_at` that is not a non-negative integer, more than 24 h after the scenario clock or more than 365 days before it is invalid, and **invalid clears** (W3). Entries of another `type` are dropped; a start up to 24 h ahead is set to the clock; the stored entry is `{type, name, started_at?}` with the normalised name. The same input as the session's last changes nothing. The rest of the op 3 applies whatever happens to `activities`. The sixth op 3 of a connection within 20 s is dropped (not recorded, nothing changes); the count is per socket, so a resumed session's new socket starts afresh, as on the real server (`gateway_handler_rate_limit.erl` on the per-socket handler state). The client counts its own op 3s against the same rule (#1154) and never sends that sixth.
- Publishing: the user's `activities` are those of the session that set its activities most recently among the sessions whose own status is online, idle or dnd (an invisible session keeps its own and contributes none), `[]` while the user shows as offline; a session's activities go when it ends and stay across a resume. The watcher's `PRESENCE_UPDATE` carries them. The fixtures' presences are served with `activities` always an array (`[]` when missing or when the user shows offline) in READY's `presences`, timeline `PRESENCE_UPDATE`s and member-list rows of members shown online, as the fixture has them (a fixture may hold entries this server would not publish, for the client's lenient reader); an offline row keeps today's shape without the key. Member-list rows then also carry the fixture presence's custom status. Off, the key is removed from every fixture presence and READY has no `gateway_features`.

`activity.toml` (`fixtures/gateway/ready_activity.json`, which is `voice_ready.json` with presences; `cargo run -p flaxative -- --devserver activity`) extends `voice`: ada (idle, "Example Quest" since 18:30:00Z, in Hangout), grace ("Example Racer" without a time, in Hangout), hedy (dnd, custom status "heads down" and "Example Farm"), linus (custom status "brb" only), relay (one entry of another type with extra members); ada is also a friend with her game in READY's `presences`, and turns dnd with "Example Quest" without a time 3 s in. `activity_unsupported.toml` is the same on a server with the flag off.

```toml
[activity]
presence_activities = true           # default false

[[activity.step]]                    # another session of the user (a phone); only a watcher sees it
name = "phone-plays"                 # optional: tests trigger it by name
# after_ms = 2000                    # optional: played that long after the first READY
kind = "other_session_presence"      # or "end_session" (session only)
session = "phone"
fixture = "op3_presence_activity.json" # its `d`, or inline: presence = { status = "online", activities = [] }
```

### Game icons

A server with the fork's game icons (game icons client plan Task 4, spec §8; `src/game_icons.rs`). It never imitates Steam: a fixed table of made-up app ids wears made-up icons, the checked-in `fixtures/game-icons/*.webp` (drawn by `images::game_icon_fixture_files`; `FLUXER_REGENERATE_FIXTURES=1 cargo test -p fluxer-devserver --test game_icons -- --ignored regenerate` rewrites them). `[activity] game_icons = true` (with `presence_activities`):

- The flag: `features.game_icons: true` in discovery and `game_icons` in READY's `gateway_features` (taken out of a fixture's list without it).
- An activity's `steam_app_id` (an integer 1 to 4,294,967,295) of a table app with an icon publishes `icon: {source: "steam", hash}` to watchers; any other id none; a bad value drops the key only. The id is never republished; a client-sent `icon` is always dropped. Without the flag the key is dropped.
- `POST /api/v1/game-icons/steam/lookup` `{"app_id": n}` (the session's token): `{"icon": {source, hash} | null}`, 400 for a bad id; an unknown route (404) without the flag. No rate limit.
- `{media}/game-icons/steam/<hash>.webp` (no token): the file verbatim as `image/webp`, `Cache-Control: public, max-age=31536000`; 404 for any other name or without the flag. `size` is ignored.
- Apps: 1000001 "Example Quest" (`q.webp`), 1000002 "Example Racer" (`r.webp`), 1000003 the race (lookup `null` and file 404 until 2 s after the first request for either, on a clock a test moves with `DevServer::game_icons_script().advance_clock`), 1000004 `big.webp` (over 128 KiB), 1000005 `wide.webp` (48×32), 1000006 `not-webp.webp` (a PNG), 1000007 no icon, 1000008 an icon whose file is a `302` to the same path on `localhost` at the request's port (`game-icons/steam/off-host.webp`: off the media host, which a client must not follow; Task 9).

`game_icons.toml` (`cargo run -p flaxative -- --devserver game_icons`) extends `activity` with READY `ready_game_icons.json`: ada plays 1000001 with its icon and its cover picture (#1523, `q-cover.webp`, 128 px), grace 1000002 with its icon and no cover (as an older server sends it), linus 1000009 "Example Glider" with its icon and a cover whose file always answers 500 (the client falls back to the icon), hedy a game added by hand (the glyph); its timeline is `activity`'s with ada's icon kept on the three-second update (`presence_update_activity_icon_and_custom_status.json`; Task 9: without it ada fell back to the glyph after 3 s), and the user's own first play of 1000003 meets the race; the step `phone-plays-racer` is the user's phone playing 1000002. `game_icons_faults.toml` extends it with `ready_game_icons_faults.json`, whose members wear the faults (ada big, grace wide, hedy not WebP, linus the race, relay the off-host redirect), and only the second guild on its timeline. `game_icons_hostile.toml` (Task 9) sends, half a second in, presences whose `icon` a client must read as none or fetch only from its media host: ada a path for a hash, grace the source `epic`, hedy extra members around a hash without a file. `game_icons_upstream.toml` is `game_icons` with `game_icons = false`: the same presences, icons included, from a server without the capability (no flag, the key dropped, no lookup, no file). `game_icons_accounts.toml` is `game_icons` with `game_icons_upstream` as its second world (`DevWorlds`, on `localhost`). Tests: `tests/game_icons.rs`; the client's end to end is `apps/flaxative/tests/game_icons_acceptance.rs`.

`activity_groups.toml` (#1536, `cargo run -p flaxative -- --devserver activity_groups`) is `game_icons` with READY `ready_activity_groups.json`, ten more members in "Forked": nine players of "Example Quest" (ada, Quinn to Xavier; a card of six rows and "+3 more"), three of "Example Racer" (grace, Yusuf, Zelda), linus alone on "Example Glider" and hedy alone on "Example Farm" (the one-player card); its timeline is only the second guild's `GUILD_CREATE`, so ada keeps her start. Test: `tests/activity.rs` (`activity_groups_scenario_has_games_of_nine_three_and_one`).

### Unread counts

A server of the fork that counts unread messages (unread counts plan, Task 9; spec §5, §10; `src/unread_counts.rs`). `[unread_counts]` turns it on:

- The capability: `features.unread_counts: true` in discovery and `unread_counts` in READY's `gateway_features`, for every session.
- READY: only a session whose `IDENTIFY` carries bit 30 (`IDENTIFY_FLAG_UNREAD_COUNTS`) gets `unread_count` and `unread_through`, and only on the read states whose channel has a message newer than the row's marker (at most 100 rows, the newest activity first). The devserver does not leave out muted rows as the fork does, so a client's own rule is what its tests exercise.
- `POST /read-states/unread-counts {channel_ids}` (1 to 100 ids, else 400): `{unread_counts: [{channel_id, last_message_id, unread_count, unread_through}]}` in request order, each channel once; the marker is the acknowledged read state, else READY's row, else `null` (every message counts). A channel that is unknown, refused, a category, a DM, a thread or in a guild the user left is left out, with no difference between them. 10 calls per 10 s per user, then 429 `RATE_LIMITED` with `Retry-After`. The request log keeps its body. Another persona than the first gets an empty answer.
- Counts are never written in a scenario: they come from the message store, by the fork's rule (every message newer than the marker, whoever wrote it, capped at 100; `unread_through` the channel's newest message, never below its `last_message_id` in READY, which a delete does not lower, as the fork's `channel_state`; `null` without messages, as for a forum). The timeline's `MESSAGE_DELETE` and `MESSAGE_ACK` change the store as its `MESSAGE_CREATE` does.

```toml
[unread_counts]
advertised = true        # false: an upstream server (no feature, no keys, the route a 404)
ready_counts = true      # false: READY carries no count, the route answers
route_failures = 0       # the first n calls of the route answer 503
refuse = ["staff-only"]  # channels (names or ids) the user may not view: never counted
```

`unread_counts.toml` (`cargo run -p flaxative -- --devserver unread_counts`) extends daily use with eight communities (`fixtures/unread_counts/*.json`): 0, 3, 42 and 150 (counted 100) unread; 7 unread of which 2 mention the user; a muted one with 5 unread and a mention; one whose channel was never read (4 messages, no read state: only the route counts it); one with a refused channel beside a counted one. Its timeline: 4 s in ada posts in #three-new, 5 s in the newest message of #forty-two is deleted, 6 s in another device reads #pings to the end. `unread_counts_upstream.toml` is the same without the capability; `unread_counts_passive.toml` has no READY counts and "Big" syncing every 2 s (`PASSIVE_UPDATES` only); `unread_counts_flaky.toml` has no READY counts and a route that fails its first two calls; `unread_counts_accounts.toml` (Task 15) is `unread_counts` with `unread_counts_upstream` as its second world (`DevWorlds`, on `localhost`). Tests: `tests/unread_counts.rs`; the client's end to end is `apps/flaxative/tests/unread_counts_acceptance.rs`.

### Large member lists

`[members.generate]` grows a guild of READY with generated members (member list ranges, #195; `src/member_list.rs`), deterministically: member `n` is `member{n:04}` (id `1558000000000000000 + n`, display name `Member {n:04}` or, for an even `n`, `member {n:04}`), until the guild has `members` in all. `online_every` (or `online`, a count spread evenly) says who is online; of the online ones, every `status_every`-th has a custom status, every `game_every`-th a game (with `[activity] presence_activities`), and every `every`-th of each `[[members.generate.roles]]` that hoisted role (a role the guild lacks is added when it has a `name` and a `position`). `[cosmetics.generate]` is a different generator and is left as it is.

```toml
[members.generate]
guild_id = "1554245914976059392"
members = 6000                # in total, the fixture's members included
online_every = 2              # or `online = 594`
status_every = 10
game_every = 25
[[members.generate.roles]]
role = "1558100000000000001"
name = "Staff"                # only for a role the guild does not have
position = 3
every = 100

[member_list]
coalesce_ms = 0               # 0: every request handled at once
offline_threshold = 1000
```

- `member_list_large.toml` extends `activity`: "Forked" with 6,000 members, 3,003 online in "Staff" (29), "Regulars" (990), "Moderators" (41) and "Online" (1,943); the 2,997 offline are hidden, so the list is 3,007 rows. Its timeline is one step (it replaces `activity`'s): two seconds after READY `member5002` (row 2,684) turns dnd.
- `member_list_offline.toml` extends `activity`: 1,500 members, 600 online and 900 offline, so "Offline" is listed.
- `member_list_stall.toml` extends `member_list_large` with `coalesce_ms = 400`: a return to a page dropped within the window is a subset of what the server holds and is answered with nothing.

`tests/member_list_ranges.rs` pins the generator, the threshold, the subscription rules and the coalescing; `existing_scenarios_are_unchanged` compares the first answer of `activity` and `cosmetics_large` with snapshots taken before these rules (`fixtures/member_list/snapshots/`).

### Member cosmetics

The whole sub-project, what its tests cover and the owner's checks: `docs/acceptance/member-cosmetics.md`; its feature list, deviations and strings: `docs/parity/member-cosmetics.md`.

Name banners behind member-list rows and name fonts, as the fork's `feature/member-cosmetics` serves them (member cosmetics plan, Task 18; `src/cosmetics.rs`). Off by default: a scenario without `[cosmetics] advertised = true` is upstream's server, with no `member_cosmetics` key in the discovery document or READY, every cosmetics route and media path a 404 `NOT_FOUND` as any unknown route, and no member carrying the `cosmetics` key (even one a fixture gave it); every older scenario's READY and member lists are byte-identical to before (`existing_scenarios_unchanged` in `tests/cosmetics.rs`, digests in `fixtures/cosmetics/scenario/existing_scenario_digests.json`). On:

- The flag: `features.member_cosmetics: true` in the discovery document and `member_cosmetics` in READY's `gateway_features` (beside `presence_activities` when game activity is on).
- The member key: `cosmetics: {nameplate: {id, asset} | null, name_font: {id, asset, format, family} | null}`, left out when neither is worn, on READY's own member, member-list rows, `GUILD_MEMBER_UPDATE` and the members the routes answer.
- The routes, behind the session's token: `GET /cosmetics/catalogue` (instance banners without `user` and `worn_by`, the fonts, the limits); `GET|POST /guilds/{g}/nameplates` (members only, else 404 `UNKNOWN_GUILD`; each banner with its uploader and `worn_by`; an upload needs CREATE_EXPRESSIONS, room under `max_guild_nameplates` (400 `MAX_GUILD_NAMEPLATES`), a name of 2–32 characters and a PNG, JPEG, WebP or GIF data URI of at least 320×64 and at most `upload_max_bytes`, else 400 `INVALID_FORM_BODY`); `PATCH|DELETE /guilds/{g}/nameplates/{id}` (the uploader with CREATE_EXPRESSIONS or anyone with MANAGE_EXPRESSIONS; the body only `name`; a delete is 204 and takes the banner off everyone); `PUT /guilds/{g}/members/@me/cosmetics` (an omitted key kept, `null` taken off; the member answers); `PUT /users/@me/cosmetics/everywhere` (202 `{guild_count, skipped_count}`; communities that block the banner skipped); `DELETE /guilds/{g}/members/{u}/cosmetics` (MANAGE_NICKNAMES and a role above the member's; `{}` or no body takes both off; 204); `GET|PUT /guilds/{g}/nameplate-blocklist` (MANAGE_GUILD; at most 200 ids, unchecked, sorted; a newly blocked banner is taken off its wearers there). The wear check is the server's (`WearCheck.ts`), in its order: an unknown banner and a banner of a community the user is not in are both 404 `UNKNOWN_NAMEPLATE`, a banner the target community blocks is 403 `NAMEPLATE_BLOCKED_IN_GUILD`, an unknown font 404 `UNKNOWN_COSMETIC_FONT`; every account may wear cosmetics. Every change of what a member wears sends `GUILD_MEMBER_UPDATE`, every change of a community's list `GUILD_NAMEPLATES_UPDATE` with the full list. No admin route is served.
- Media, without a token: `nameplates/{id}/{hash}.webp` is a 640×128 picture drawn for the id (`images::nameplate_frames(id, animated)`), a still WebP, or with an `a_` hash and `animated=true` (or no parameter) a 12-frame animation whose first frame is the still one; `cosmetic-fonts/{id}/{asset}.{ttf|otf}` is the scenario's font file verbatim (`font/ttf` or `font/otf`, `X-Content-Type-Options: nosniff`, `Cache-Control: … immutable`) for a font of the catalogue with that asset and format, 404 otherwise.
- Simplifications: an upload's picture is not converted or stored (its media path draws a banner as for any id) and only a GIF counts as animated; deletes, blocks and "everywhere" apply at once rather than through background jobs; no rate limits; the user's own cosmetics in a community that arrives by a timeline `GUILD_CREATE` ("Second Guild") are not in that dispatch on a later session.

`cosmetics.toml` (`cargo run -p flaxative -- --devserver cosmetics`) extends `activity` (game activity in the rows, #1413) and adds orla (offline) and Zoé (online; `é` is in neither test font, so her name falls back) to "Forked". There ada wears the animated instance banner "Aurora" and "Cosmetics Sans", relay the community banner "Harbour lights" of "Second Guild", grace (playing "Example Racer") the instance banner "Tide", orla "Dunes", Zoé "Cosmetics Serif"; the signed-in user wears nothing. "Second Guild" owns "Harbour lights" and the animated "Fireflies", which "Forked" blocks; a community the user is not in owns "Elsewhere". The step `lanterns` (6 s in, or `server.cosmetics_script().trigger("lanterns")`) adds "Lanterns" to "Second Guild". `cosmetics_unsupported.toml` is the same on upstream (`advertised = false`). `cosmetics_large.toml` extends `activity` with "Forked" grown to 1,000 members (`member0001`, …, every third online) and 200 instance banners ("Banner 001", …, every twentieth animated), each worn by one of the first 200 generated members. `cosmetics_accounts.toml` (the client's acceptance tests, Task 34) is `cosmetics` with the second persona `demo2` ("dora", grace's id) and `[worlds] second = "cosmetics_unsupported"`, its steps played only by name: `lanterns`, and `paper_boats`, which adds "Paper boats" to "Forked". Every persona's `READY` says `member_cosmetics` when the server has them; members in voice carry `cosmetics` in `READY`'s voice states, and every change of what a member wears is followed by a `GUILD_MEMBER_LIST_UPDATE` to each session subscribed to that guild's list (the real gateway follows every `GUILD_MEMBER_UPDATE` with one; here only these changes do, so older scenarios' sessions get the frames they got before); and when the user leaves a community, its banners they wear elsewhere come off (`GUILD_MEMBER_UPDATE`, the fork's `source_left` job). The fonts are `fixtures/fonts/cosmetics-{sans.ttf,serif.otf}` (see its README); `fixtures/media/nameplate_sample.webp` is a 640×128, 3-frame animated WebP for the client's decode tests.

```toml
[cosmetics]
advertised = true                    # default false: upstream's server
catalogue = "cosmetics/scenario/catalogue.json"          # CosmeticsCatalogueResponse
guild_nameplates = "cosmetics/scenario/guild_nameplates.json" # [{guild_id, nameplates}]
members = "cosmetics/scenario/members.json"  # {guild_id, users, members, presences} added to READY
wearing = "cosmetics/scenario/wearing.json"  # [{guild_id, user_id, nameplate_id?, name_font_id?}]
blocklists = "cosmetics/scenario/blocklists.json" # {guild_id: [banner ids]}

[cosmetics.font_files]               # the file of each font of the catalogue, by id
"1560000000000000201" = "fonts/cosmetics-sans.ttf"

[cosmetics.generate]                 # members and instance banners drawn in code
guild_id = "1554245914976059392"
members = 1000                       # the guild's members in all
banners = 200                        # each worn by one generated member

[[cosmetics.step]]                   # another member changes a community's banners
name = "lanterns"                    # tests trigger it by name
after_ms = 6000                      # optional: played that long after the first READY
kind = "nameplates_update"           # GUILD_NAMEPLATES_UPDATE with the full list
guild_id = "1554245914976059393"
add = "cosmetics/scenario/step_lanterns.json" # banners added (or replaced by id)
# remove = ["…"]                     # banners deleted, taken off their wearers
```

#### Personal name banners

A banner a member uploads for themselves and wears in the communities they choose, as the fork's `feat-personal-nameplates` serves it (personal name banners client plan, Task 5; `src/personal_nameplates.rs`, the resolve in `src/cosmetics.rs`). Off unless `[cosmetics.personal] advertised = true` (beside member cosmetics): without it the server is the fork before them, with no `personal_nameplates` key in discovery or READY, no `nameplate_flags` on guild objects, every personal route a 404 as any unknown route (`GET /guilds/{g}/members/@me/cosmetics` included) and `personal_nameplate_id` in a body ignored; the member cosmetics scenarios send the same discovery features, READY and member lists, byte for byte, as before (`existing_cosmetics_scenarios_unchanged` in `tests/personal_nameplates.rs`, digests in `fixtures/cosmetics/scenario/cosmetics_scenario_digests.json`). On:

- The flag: `features.personal_nameplates: true` and `personal_nameplates` in every persona's READY `gateway_features`; every guild object (READY, `GUILD_UPDATE`, a timeline `GUILD_CREATE`, the PATCH answer) carries `nameplate_flags`, 0 included.
- The routes, keyed by the caller's **slot**, never a banner id: `GET /users/@me/nameplates` (`{nameplates: [{id, asset, animated, slot, worn_in_count}], limits: {max_personal_nameplates, upload_max_bytes}}`, slot order, empty slots left out); `POST /users/@me/nameplates` `{image}` (the lowest empty slot below the limit, which keeps its id for the life of the account; 400 `MAX_PERSONAL_NAMEPLATES` when full, 403 `MISSING_PERMISSIONS` at limit 0, 503 `SERVICE_UNAVAILABLE` with `Retry-After: 5` while that slot is still being removed, the image checked as a community banner's); `PUT /users/@me/nameplates/{slot}` (a new picture and hash, the same id; 403 past the limit, 404 `UNKNOWN_NAMEPLATE` for an empty slot); `DELETE /users/@me/nameplates/{slot}` (204, taken off every wearer at once, the slot "being removed" for `removing_ms`); a slot that is not 0–9 is 400 `INVALID_FORM_BODY`; `GET /guilds/{g}/members/@me/cosmetics` (`{nameplate_id, personal_nameplate_id, name_font_id, personal_displayed}`).
- Wearing: `personal_nameplate_id` on `PUT /guilds/{g}/members/@me/cosmetics` and `PUT /users/@me/cosmetics/everywhere` (whose answer gains `hidden_count`), checked as `WearCheck` P2–P4: another user's id, a community banner's and an unknown one are all 404 `UNKNOWN_NAMEPLATE`, a slot past the limit 403 `MISSING_PERMISSIONS`, a blocked one 403 `NAMEPLATE_BLOCKED_IN_GUILD` (skipped by "everywhere"). The moderator reset's `nameplate` takes off both slots, `personal_nameplate` only the member's own; a newly blocked id comes off its personal wearers there.
- What members see (spec §5.5): the member's own banner with `personal: true` where they wear it, the community's bit 0 (`HIDE_PERSONAL_NAMEPLATES`) is clear, it is theirs and available, its slot below their limit and not blocked there; otherwise the community slot (the fallback). Every change of what shows sends `GUILD_MEMBER_UPDATE`.
- `PATCH /guilds/{g}` takes `nameplate_flags` with bit 0 only (any other bit is 400 `INVALID_FORM_BODY`, as `PersonalDisplaySwitch.prepare`); the stored value's other bits stay; a change re-sends every member there who chose their own banner.
- Media: a member's own banner's picture follows its hash (`images::personal_nameplate_frames(id, still_hash, animated)`), so a replace draws a new one.
- Uploads and replaces share the fork's `PERSONAL_NAMEPLATE_UPLOAD` limit (#1522): 5 per user in 10 minutes (`upload_limit`, 0 for none; `upload_window_ms`), every request counted, refused ones too, as the fork's route middleware counts them; past it a 429 `RATE_LIMITED` with `Retry-After` in whole seconds and `retry_after`. `encode_busy = true` plays a full encode queue: an upload or replace that passes its checks answers 503 `SERVICE_UNAVAILABLE` with `Retry-After: 5` (the fork's `NameplateImageService`). Tests: `uploads_and_replaces_share_a_rate_limit`, `busy_encoder_answers_503_with_retry_after`.
- Simplifications: the jobs run at once; no other rate limit (deletes, lists, and the 4 flag changes per 10 minutes).

`cosmetics_personal.toml` (`cargo run -p flaxative -- --devserver cosmetics_personal`) is `cosmetics` with a community "Quiet Room" (ada's; the user and ada are members) that hides members' own banners, and "Forked"'s flags at 0b100 (an unknown bit the client must keep). ada wears her animated banner in both: "Forked" shows it, "Quiet Room" her fallback "Dunes"; the step `ada_replaces` (3 s in, or by name) replaces its picture. grace's limit is 0: she still has a still banner from before and wears it in "Forked", which shows her "Tide". The signed-in user has one empty slot (the default limit, 1).

`cosmetics_personal_busy.toml` (`cargo run -p flaxative -- --devserver cosmetics_personal_busy`, #1522) is `cosmetics_personal` with a full encode queue (`encode_busy = true`): every upload and replace that passes its checks answers 503 with `Retry-After: 5`, so the "Your banner" card's busy text can be tried; its rate-limit text by sending a sixth upload or replace within 10 minutes in either scenario.

`cosmetics_flags.toml` (`cargo run -p flaxative -- --devserver cosmetics_flags`; flag banners, #1528) is `cosmetics_personal` on a server with flag banners (`features.flag_banners`, `flag_banners` in READY): the wear routes take `flag` (a code of the fork's list of 253, else `INVALID_FORM_BODY`; `null` clears), the reset `{flag: true}` (and `{}`), `GET …/members/@me/cosmetics` answers `flag` and `flag_displayed`, and `PATCH /guilds/{g}` takes `nameplate_flags_mask` (1, 4 or 5: `(stored & !mask) | (flags & mask)`; without it bit 0 alone, as before). In "Forked" (flags 0): ada CA, relay SE, grace JP, orla FR, Zoé CA-QC, and two new members, Mateo US and Nadia US-MD, who wear only a flag. "Quiet Room" hides personal banners and flags (5); ada wears CA there too. The client draws every flag from art it bundles: no flag art is served. Tests: `tests/flag_banners.rs`.

`cosmetics_personal_accounts.toml` (the client's acceptance tests, personal name banners client plan Task 10) is `cosmetics_personal` with the second persona `demo2` ("dora", grace's id, so at limit 0 with a banner from before) and `[worlds] second = "cosmetics_personal_accounts"`: the same users, ids and communities again on `localhost`, a second server whose account must never see, send or forget the first's. Its step `ada_replaces` is played only by name.

```toml
[cosmetics.personal]
advertised = true
max_personal_nameplates = 1          # everyone's limit (1 when absent)
removing_ms = 2000                   # a deleted slot answers 503 to an upload this long

[cosmetics.personal.nameplate_flags] # guilds with flags; every other one sends 0
"1554245914976059410" = 1

[[cosmetics.personal.limit]]         # one user's limit
user_id = "1554240000000000004"
max = 0

[[cosmetics.personal.banner]]        # a banner a user has when the server starts
user_id = "1554240000000000002"
slot = 0
id = "1446000000000000011"
asset = "a_ada0c0de"

[[cosmetics.step]]                   # a member replaces their own banner's picture
name = "ada_replaces"
after_ms = 3000
kind = "personal_replace"
user_id = "1554240000000000002"
slot = 0
asset = "a_ada1c0de"
```

The wearing file's entries take `personal_nameplate_id` too.

### Two worlds and personas

For the client's several accounts (multi-instance plan, Task 2; spec §12). `DevWorlds::spawn(fixtures, "multi")` starts two servers: `first`, the scenario's own world on `http://127.0.0.1:<port>/`, and `second`, the scenario its `[worlds] second` names, on `http://localhost:<port>/` (bound on `127.0.0.1` too; only the URL keeps the name), so the two differ in host as well as port. Each has its own discovery document (every endpoint on its own origin), users, communities, DMs and tokens. `DevServer::spawn_on(fixtures, scenario, WorldHost::Localhost)` starts one server on `localhost`. `DevWorlds::try_spawn_on_port(fixtures, scenario, port)` starts the first world on the loopback `port` and answers `None` for a scenario with one world: the client's `--devserver` starts its scenario this way, so `--devserver multi` serves both worlds. Scripts are played through each world's own server (`worlds.second.chat_script()`).

- `multi.toml` is `basic` with a second persona: `demo2` / `demo` (`SECOND_LOGIN`) signs in as "dora" (`fixtures/rest/{login_ok_demo2,ready_demo2}.json`), a member of "Forked" with a DM with `demo`; its theme is light.
- `multi_second.toml` is the second world (`fixtures/worlds/second/`): `other` / `demo` (`OTHER_LOGIN`) signs in as "otto". Its only guild reuses the id of "Forked" and its `#general` id under other names ("Elsewhere", `#lobby`, with its own history), so data that reaches the wrong account shows as a wrong name; one DM, with "zed". `demo` and `demo2` are not logins there, and `other` is not one on the first world.
- Every token is made up (`flx_FIXTURE…DEMO2`, `flx_FIXTURE…OTHER`; tokens handed out while the servers run are `devserver-token.<n>`, numbered across both worlds). A token of one world is refused by the other: 401 over REST, 4004 on the gateway.
- Personas: the first persona is the scenario's own user and every handler answers as it, as before. Another persona's token is accepted everywhere, but only these handlers answer as that persona: login, logout, `GET /users/@me`, `GET|PATCH /users/@me/settings` (its own settings; a `PATCH` sends `USER_SETTINGS_UPDATE` to its own sessions), `POST /users/@me/channels` (its own DM; the DM of two personas, one channel seen from both sides, so `demo` opening a DM with `demo2` gets theirs; else a DM of its own opened now, announced with `CHANNEL_CREATE` to its own sessions), `GET|POST /channels/{id}/messages` (only channels of its own `READY` and the DMs it opened; it is the author of what it sends), typing, the message ack and `POST /read-states/ack` (answered and sent as `MESSAGE_ACK` to its own sessions, the first persona's read states untouched), and the gateway's `READY` (its own fixture with the live voice states). An account's own dispatches (`USER_UPDATE`, `USER_SETTINGS_UPDATE`, `USER_GUILD_SETTINGS_UPDATE`, `MESSAGE_ACK`, relationships, saved messages, pinned DMs, memes, `GUILD_CREATE` and the channel events of a DM) reach only that persona's sessions; the first persona's DMs with other users stay its own (404 and no dispatch for another persona), and a persona other than the first gets no dispatch of a guild it is not in. Every other dispatch reaches every session of the world. The account routes (password, two-factor, sessions, disable, delete) are the first persona's, and the sessions they end are the first persona's only: other personas' tokens and connections go on.
- `server.request_log()` returns the `RequestLog`: `entries()` lists every request the server received (`SeenRequest {path, method, multipart, auth, body}`: `multipart` when the body is `multipart/form-data`; `body` the JSON body, at most `BODY_KEPT` (64 KiB), of a request to a member cosmetics route (a path naming `cosmetics` or `nameplate`) or a `PATCH /api/v1/guilds/{id}`, so a test can tell which fields reached the server; never a login's or any other route's, which may hold a password, a code or a token), gateway `IDENTIFY`s and `RESUME`s as path `/gateway` with method `WS`, with `AuthSeen::{None, Own(user), Foreign, Unknown}`: no token, a live session of this world (the user it signs in), a token of the other world of the same `DevWorlds`, or anything else (an ended session's included). `clear()` forgets them. No token is stored.
- `multi_presigned.toml` is `multi` with presigned uploads on the first world (the second world is `multi_second`, unchanged).
- `multi_soundboard.toml` is `multi` with the soundboard on one world only (#1407 across accounts): the first world keeps the default `[voice] soundboard` (`unadvertised`, probed and found); the second is `multi_second_upstream.toml`, `multi_second` with `soundboard = "missing"` (an upstream-like server). `[voice] soundboard` is each world's own: every world reads it from its own scenario.
- Two steps of the security tests (multi-instance plan, Task 31; spec §11), off unless a test sets them: `server.redirect_api_to(Some(origin))` answers every API request (`/api/v1/…`, after logging it) with a `307` to the same path and query on `origin`; `server.upload_urls_on(Some(origin))` makes `POST /channels/{id}/attachments` hand out upload URLs on `origin`, which that world does not know (its `PUT` is a 403 there). `None` ends either.

```toml
# The scenario's own world (defaults shown):
[instance]
login = "demo"                       # the first persona's login
login_ok = "rest/login_ok.json"      # its answer; its token is the first session's
well_known = "rest/well_known.json"  # the discovery document

[[persona]]                          # another login on this world
login = "demo2"
login_ok = "rest/login_ok_demo2.json" # its token; its user is ready's
ready = "rest/ready_demo2.json"      # its READY (paths under fixtures/)

[worlds]
second = "multi_second"              # the scenario DevWorlds::spawn starts on localhost
```

`existing_scenarios_unchanged` (`tests/worlds.rs`) keeps every other scenario's demo login and `READY` as they were before personas: their digests are recorded in `fixtures/worlds/existing_answers.json`.

## How to use it

In tests, inside a tokio runtime:

```rust
let server = fluxer_devserver::DevServer::spawn(Path::new("fixtures"), "basic");
let api = fluxer_api::ApiClient::new(server.instance_url.clone(), installation_id);
// log in with DEMO_LOGIN / DEMO_PASSWORD, connect to `discover().await?.endpoints.gateway`
```

`server.chat_script()` returns a `ChatScript`: `trigger("reaction-burst")` plays a named `[[textchat.step]]`, `run(&ChatStep::…)` any step, `names()` lists them.

`server.voice_script()` returns a `VoiceScript`: `trigger("airhorn")` plays a named step, `run(&VoiceStep::…)` any step, `names()` lists the named ones, `streams()` the screen shares going on, and `subscribe()` yields every step played from then on (timed ones included) with its connection and channel resolved; the fake voice room of `--devserver voice` follows it to make members speak. `set_media_server(endpoint, token)` points later joins at a real media server instead of the scenario's fake endpoint, with `VOICE_SERVER_UPDATE` sent before the connection's `VOICE_STATE_UPDATE` as the real server does; the application's end-to-end voice test uses it with a local `livekit-server`.

`server.admin_script()` returns an `AdminScript`: `trigger("other-client-reorders-roles")` plays a named `[[serveradmin.step]]`, `run(&AdminStep::…)` any step, `names()` lists them; `member(guild, user)` and `roles(guild)` show the guild as administration changed it; `set_max_roles(n)` and `lock_next_reorder()` turn the role limit and the reorder lock; `recorded()` lists every administration request accepted (`RecordedRequest {method, path, body, sudo_token}`); `index_members_first()` makes the next member search answer `indexing: true`; `set_account_has_2fa(bool)` switches the identity check between password and TOTP.

`server.profile_script()` returns a `ProfileScript`: `trigger("other-device")` plays a named `[[profile.remote]]` step, `names()` lists them.

`server.cosmetics_script()` returns a `CosmeticsScript`: `trigger("lanterns")` plays a named `[[cosmetics.step]]` (`CosmeticsScriptError::NotAdvertised` on a server without member cosmetics), `names()` lists them.

`server.presence()` returns a `PresenceWatch`: `ops()` (the `d` of every op 3 received), `op3_dropped()` (the op 3s dropped past the rate limit of 5 per 20 s per connection, which a server with game activity applies) and `op3_room()` (how many more it takes now, counted over every connection), `published()` and `subscribe()` (the `PRESENCE_UPDATE`s a friend's session gets), and for game activity `trigger("phone-plays")` (a named `[[activity.step]]`), `run(&ActivityStep::…)` (any step), `step_names()`, and `set_clock_ms(Some(ms))` (pins the scenario clock that `started_at` is checked against; the system clock by default). `server.passive_tick()` plays a passive-sync tick now.

`server.update_feed()` returns the `UpdateFeed`: `feed_base()` (`<instance>/_update/feed`, the client's feed base with `--devserver`), `set_scenario(UpdateScenario::…)`, `stall_assets(true)` (asset downloads send their first bytes, then stall), and `requests()` (each feed or asset request, with whether it carried an `Authorization` or `Cookie` header). `FAKE_BUILD_VERSION`, `NEWER_VERSION` and `NEWEST_VERSION` are the versions it uses.

`DevWorlds::spawn(fixtures, "multi")` starts two worlds (see Two worlds and personas); `server.request_log()` says which token reached which world.

`spawn` panics if the fixtures cannot be loaded; `try_spawn` returns the `Error` instead. `try_spawn_on_port(fixtures, scenario, port)` serves on a given loopback port (`0`: an ephemeral one), for a test that restarts a client against the same instance URL. Dropping the `DevServer` stops the server and its gateway sessions. Each server has its own state, so tests can run in parallel.

From a shell, `cargo run -p fluxer-devserver -- --fixtures fixtures --scenario basic [--update-scenario bad-sha]` prints the instance URL and serves until interrupted. `cargo run -p flaxative -- --devserver` starts it in-process and points the client at it.

## What it depends on

`fluxer-proto` (frames, fixture validation), `fluxer-gateway` (only its zstd stream codec), `image` (encoding of the fixture pictures; reading the size of uploaded ones), `axum` (HTTP), `hyper` / `hyper-util` and `tokio-tungstenite` (the WebSocket upgrade is done by hand on axum's connection so the server uses the same tungstenite as the client), `tokio`, `futures-util`, `toml` (scenario files), `sha2` (the fake update's SHA-256, the synced preferences' base hash), `ring` (HMAC-SHA-1 of the TOTP check; already linked by the workspace), `serde`, `serde_json`, `thiserror`, `tracing`, `url`, `clap` (the binary). Tests drive it with `fluxer-api`, `fluxer-gateway` and, for the endpoints `fluxer-api` does not have yet (the text chat's, member cosmetics'), plain `reqwest`. Never compiled into release builds.
