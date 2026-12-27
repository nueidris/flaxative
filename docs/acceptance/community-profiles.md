# Community profiles acceptance (a slice of sub-project 20)

The acceptance list of the Community profiles spec §2
(`docs/superpowers/specs/2026-12-06-flaxative-community-profiles-design.md`, items 1–10): what
the automated suite covers, the checklist only Charles can run on the real instance with a web
client open on a second account, the known gaps (spec §14) and the open issues. Written by
Community profiles 13 of `docs/superpowers/plans/2026-12-06-flaxative-community-profiles.md`
(tracking issue #1092).

**Result: not accepted yet.** Everything an agent can check without an account is covered by
tests against fixtures and the devserver and is green locally. Every item still needs the
checklist below on the real instance. Nothing here was run against the live instance, a web
client, or on Windows.

## What was tested

- **Commit:** `feat-community-profiles` with Community profiles tasks 1–12 merged, plus this task.
- **By an agent, without credentials:** `cargo xtask ci` on Linux (without
  `FLUXER_SCREENSHOT_TESTS`: the new goldens are drawn on lavapipe in the CI image by the main
  session) and the Windows clippy. Not set: `FLUXER_DESKTOP_TESTS`, `FLUXER_LIVEKIT_TESTS` (no
  test of this slice needs a display or a media server).

### The end-to-end tests

`apps/flaxative/tests/community_profile_acceptance.rs` runs the whole client (the store, the
runtime with `profile_rt`, REST and the gateway over loopback) against the in-process devserver
playing `fixtures/scenarios/community_profile.toml` (two communities: "Forked", where the user
may change their nickname, and "Big", where they may not) or `community_profile_off.toml` (the
same instance without per-community profiles). The settings screen is driven as the window
drives it: each click is a `screens::settings::Message` through `apply_local` and
`update_with`, and what the screen asks of the shell is carried out as `flaxative_ui::app` does
(a fake open dialog, real files in a temporary directory, the crop step, the cropped PNG named
with `LocalFiles::keep_pasted`). What the server took is read from the devserver's own routes
(`GET /users/{me}/profile?guild_id=`, the member media routes) and from the session's `--record`
output. The "second client" is a plain `ApiClient` signed in to the same devserver as the same
account: its `PATCH /guilds/{g}/members/@me` is what a save in the web app would be.

| Test | Spec §2 | What is asserted |
| --- | --- | --- |
| `the_selector_and_a_community` | 1, 2 | The tab opens on "Global profile", not disabled, with the communities in the rail's order (both of the scenario's). Choosing Forked asks for `GET /users/{me}/profile?guild_id=` once, afresh; the form holds what the community has (a nickname and pronouns set beforehand by the second client) and equals what the devserver answers; the title is "Profile customization for Forked"; the instance grants per-community profiles; the Badges panel is not in the page. Nothing sent. |
| `texts_and_colour_save_and_show_in_that_community_only` | 3 | Nickname, pronouns, bio and colour typed: the preview shows them, nothing sent. Save: one `PATCH /guilds/{Forked}/members/@me` with exactly `accent_color`, `bio`, `nick`, `pronouns`, no `PATCH /users/@me`; "Community profile updated"; the devserver has the values and the form equals them; the member list row in Forked shows the nickname (from `GUILD_MEMBER_UPDATE`); the popout of the user in Forked shows the nickname, bio, pronouns and colour. Big's member and member profile, and the global profile, are unchanged. |
| `modes_round_trip_through_the_devserver` | 4 | Avatar: "Use custom image" opens the source picker, "Upload a file" the dialog, a PNG the round crop; the preview draws it; Save sends only `avatar` as a `data:` URI; the devserver serves the cropped PNG byte for byte under the member's hash, flags 0; Big has no community avatar. "Don't show": `{"avatar": null, "profile_flags": 1}`, no hash, flag 1 stored. "Use global profile": `profile_flags` `null`, flags 0. The banner the same way (the 17:6 crop, served byte for byte; "Don't show" gives flag 2 and a preview without a banner; back to the global one). After every save the form equals what the devserver answers. Never `PATCH /users/@me`. |
| `unsaved_changes_block_the_selector_and_the_tabs` | 5 | With unsaved pronouns: the selector is disabled; choosing Big, choosing "Global profile", another tab, the close button and Escape (the screen's, as no overlay is open) each flash the bar (five flashes); still on Profile, on Forked, the draft untouched. Reset: the selector works again. Nothing sent. |
| `no_nickname_permission` | 6 | In Big the form says the nickname cannot be changed; a typed nickname does not change the draft; pronouns do and save alone (`{"pronouns": …}`); "Community profile updated". |
| `off_scenario_saves_only_what_the_server_takes` | 7 | On `community_profile_off`: no per-community profiles, the avatar's custom mode allowed and the banner's refused; "Change banner" opens no source picker and no dialog; a typed bio and a colour do not change the draft; the nickname, the pronouns and "Don't show" for both pictures do. Save: no `bio` or `accent_color` in the body, `profile_flags` 3; afterwards the form equals what the devserver answers, so "saved" means saved (Review Focus 1). |
| `the_guild_menu_leads_there` | 8 | The scenario has no member cosmetics: the guild menu's "Edit community profile" is `OpenCommunityProfile(Forked)`, which opens Settings → Profile on Forked with its form. With unsaved changes, Big's row opens the waiting draft and flashes the bar; the scope stays Forked. (The sheet's "Edit in Profile settings" on a server with member cosmetics is `crates/flaxative-ui/tests/cosmetics_picker.rs`'s.) |
| `a_change_from_elsewhere` | 9 | The second client saves only a bio and pronouns while the form is clean (an unchanged member in its `GUILD_MEMBER_UPDATE`): the form follows both, still clean. It saves a nickname and a bio: the form follows both, still clean. Then the user types a nickname and the second client saves another nickname and bio: the typed nickname stays, the bio follows, the server's nickname is the new one, the bar stays; and once more with only a bio: it follows under the typed nickname. This client sent nothing. |
| `the_log_holds_no_text` | 10 | A save with a marked nickname, pronouns and bio and two picked files whose names carry a mark: the body has `avatar`, `banner`, `bio`, `nick`, `pronouns`; both pictures stored. The form's `Debug` holds no text. The log and the recording are checked (below). |

The test binary captures the log of the whole process (every level, one subscriber) and every
test ends by checking all of it so far: no nickname, pronouns or bio mark, no picked file's name
or path, no `data:` URI, no base64 run. The last test to finish therefore checks the whole
file's run. `the_log_holds_no_text` also checks its recording (`rest.jsonl`, `gateway.jsonl`):
no picked file's name or path, no image body. Saved texts are recorded as any text the server
sends is (Profile spec §10.4), so the recording is not checked for them.

The layers under it have their own tests: `crates/fluxer-proto/tests/member_profile_patch.rs`,
`crates/fluxer-api` (`update_own_member_profile`), `crates/fluxer-devserver/tests/member_profile.rs`,
`crates/flaxative-core/tests/community_profile_{ports,draft,reducer,selectors}.rs` (with the
property tests `request_applied_to_the_server_gives_the_draft` and
`no_sequence_writes_the_other_profile`), `apps/flaxative/tests/community_profile_runtime.rs`,
`crates/flaxative-ui/tests/{settings_profile_scope,settings_profile_community}.rs`, the search
(`settings_search.rs`) and the sheet's row (`cosmetics_picker.rs`), and the screenshots of
`COMMUNITY_PROFILE_SCREENS`.

Deviations from the plan's wording, all in the test's header too:

- Item 1's search box and item 2's line under the selector are drawn by the UI; the end-to-end
  test reads the store and the page's models, and leaves them to `settings_profile_scope.rs`
  (which clicks the select and reads the drawn texts).
- Item 3's "the other community's profile answer is unchanged" is checked on the devserver (Big's
  member and member profile, and the global profile), not through a second popout.
- Item 9's "second devserver client" is the same account on a second `ApiClient`, which is what
  the web app on another device is; the devserver has no scripted step for a member change.
- `the_log_holds_no_text` cannot run last (tests of one binary run in parallel), so every test
  checks the whole log so far, and the last one to finish covers the run.

## Charles's checklist (the real instance)

Run it once with Flaxative and the web client open, the web client signed in as a **second
account** that shares at least two communities with you. About fifteen minutes. Keep the log
(`--debug-info` and the log file) for item 10. Pick one community where you may change your
nickname (call it A), another community (B), and if you have one, a community where you may not
change your nickname (C).

1. **The selector, and what the instance grants.** Settings → Profile: "Profile type" sits above
   the form, on "Global profile". Open it: "Global profile", then your communities with their
   icons (or initials on a dark disc), in the order of the server rail; typing filters them by
   name. *Instance check:* whether your instance grants `feature_per_guild_profiles` is not
   known (spec §14). Choose A: if the notice "Customizing your banner, accent color, and bio
   for individual communities is not enabled on this instance. …" shows between Pronouns and
   Avatar, it does not, and only items 2, 3 (nickname and pronouns), 4 (the avatar), 5, 6, 7,
   8, 9, 10 apply until the instance's limit configuration turns it on (its admin panel). Note which you
   saw. Also note whether "Use custom image" under Banner is greyed while the avatar's is not
   (no banner grant).
2. **A community.** With A chosen: the title reads "Profile customization for A", the line under
   the selector says you are editing your per-community profile; the form shows what A has now
   (your current nickname there, if any); the username, display name, profile local time,
   badges, community tag and name style are gone. The preview card beside the form is your card
   in A. Choose "Global profile" again: the global page comes back.
3. **Texts and colour.** In A set a nickname, pronouns, a bio and an accent colour, "Save
   changes": "Community profile updated", the bar goes. In the web client (second account),
   without reloading: your nickname in A's member list and on your messages there; your popout
   in A shows the bio, pronouns and colour (reopen it if it was open). In B your global name,
   bio and colour are unchanged, in both clients.
4. **Avatar and banner.** In A, Avatar → "Use custom image": the source picker; upload a PNG or
   JPEG, crop it, save. Both clients show it in A only (B keeps your global avatar). "Don't
   show", save: the default avatar in A. "Use global profile", save: your global avatar is back
   in A. The same for the banner: custom (17:6 crop), "Don't show" (your popout in A shows the
   accent colour only), "Use global profile". If the instance grants animated avatars, a GIF
   should work as the custom avatar too.
5. **The guard.** Type something in A's form: the selector greys out and cannot be opened;
   another settings tab, the close button and Escape each flash the bar red and do nothing else.
   "Reset" restores the form and the selector works again.
6. **No nickname permission.** Choose C (where you may not change your nickname): "Community
   nickname" is greyed with "You can't change your nickname here"; pronouns (and the rest, if
   granted) still save. Without such a community, skip it (the devserver test covers it).
7. **Without per-community profiles.** Only if item 1 showed the notice: "Use custom image" is
   greyed for the banner only, the accent colour and the bio are disabled and faded; the
   nickname, pronouns, a still avatar, "Use global profile" and "Don't show" work and save, and
   the web client shows exactly what was saved (nothing reverts on reload). An instance older
   than fluxerapp/fluxer PR 4799 does not keep the avatar: the form goes back to the one before
   and says "Your community avatar wasn't changed. …" under it. If the instance grants the
   feature, the devserver and store tests cover this item.
8. **The guild menu.** Right-click A in the rail (or open its header menu): "Edit community
   profile". On a server with member cosmetics (likely yours) it opens the name style sheet;
   its first row "Nickname, avatar, banner, bio, pronouns and accent color" with "Edit in
   Profile settings" closes the sheet and opens Settings → Profile on A. Without cosmetics the
   row opens that page directly. Try it with unsaved changes on the page: the page shows the
   waiting draft and the bar flashes.
9. **A change from elsewhere.** With A's page open and clean in Flaxative, change your nickname
   and bio in A from the web client signed in as **you** (Settings → Profile → Profile type →
   A there): Flaxative's form follows. Then type in the nickname field in Flaxative and change
   the nickname and bio again on the web: your typed nickname stays, the bio follows, the bar
   stays. Then change only the bio (or only the pronouns) on the web: the open form follows it
   too, clean or with your typed nickname kept.
10. **Privacy.** Search the log (`--debug-info` output and the log file) for your community
    nickname, bio and pronouns, for the name or path of a picked file, and for long base64
    runs: none should be there.

## Known gaps (spec §14)

- No request was made to any server: every exchange is from reading the fork's source at
  `ba98441b4`, and the devserver mirrors it. Whether the running instance is at that version
  for these routes was not checked.
- **Whether the instance grants `feature_per_guild_profiles`**, banners and animated avatars is
  not known; checklist item 1 tells. Without it only nicknames, pronouns and a still avatar can
  be set, the avatar only on a server with fluxerapp/fluxer PR 4799.
- The server stripping a member's pictures when the account loses the feature, and a grant
  removed while a custom picture exists: the form reads what the server says (spec §14).
- The order of the original's selector and what the original's preview shows for an empty
  community bio were not established; Flaxative uses the rail's order and the global texts.
- Unknown bits of `profile_flags` would be overwritten by a save, as in the original.
- The media proxy's handling of a member's animated banner was not observed.
- Timed-out, unconfirmed, unclaimed and limited accounts were exercised on the devserver only
  (`community_profile_timed_out`, `_unverified`, `_limited`).
- The redrawn `settings_profile*` goldens (the selector moves the page down) and the cosmetics
  sheet scenes (its new row) are reviewed side by side by the main session.

## Open issues

- **Tracking:** #1092 (this work; it also answers #1414 part 2, a way to set the community banner
  the member list draws).
- **Found here, fixed:** a change made elsewhere to only the bio or the pronouns was taken for
  the echo of the form's own save and not followed; the form now waits for exactly one echo per
  save (`CommunityEdit::echo_due`, spec §17).
- **Related:** the rich bio editor #1098 (the community bio follows it); the parity remainder
  #1243.
- **Decisions (spec §15):** none is open as an issue; the recommended answers were built (Q1 the
  page behind "Profile type", Q2 the sheet on servers with member cosmetics leads there, Q3 a
  custom avatar without animated avatars, Q4 a custom banner needs the banner grant, Q5 the page
  offered without per-community profiles, Q6 only changed members, Q7 the preview shows what
  others will see, Q8 a fresh load with "Try again", Q9 back to "Global profile" when the tab
  is left clean, Q10 the rail's order, Q11 the nickname also in the member menu, Q12 plain-text
  bio, Q13 profiles forgotten on `GUILD_MEMBER_UPDATE`, Q14 this checklist).
