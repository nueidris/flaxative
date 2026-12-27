# Flaxative — Community profiles design (a slice of sub-project 20, the parity remainder)

Date: 2026-12-06. Status: **written for Charles, who asked for this sub-project; not yet
reviewed by him. Built** by the plan's thirteen tasks (`feat-community-profiles`); §17 says
where the build differs from this text, and `docs/acceptance/community-profiles.md` is his
checklist. Implementation starts without asking him again, so every open question has
a recommended answer that the plan builds on. They are listed in §15 so that he can overrule
any of them later.
Tracking issue #1092 ("Profile: per-community profiles (profile type, community avatar,
banner, bio, pronouns, accent colour)"). Deferred by the Profile spec
(`2026-11-20-fluxer-native-profile-design.md` §3 rows 2, 6, 14; §12; §17 Q1) and listed as
`later (20)` in `docs/parity/profile.md`. #1414 part 2 (a way to set the community banner
that the member list draws) is answered by this work.

Decisions are marked like this:
- **[Charles]**: Charles decided it, and it is binding.
- **[our call]**: this design chose it. Charles may overrule it; §15 lists them all.

Paths:
- "Original" means the web client of the fork Charles runs, at `ba98441b4`, read only. Its
  paths are written `fork:` from the fork's root; `MP/` =
  `fork:fluxer_app/src/features/user/components/modals/tabs/` (`MyProfileTab.tsx` and
  `my_profile_tab/`), `app/` = `fork:fluxer_app/src/features/`, `api/` =
  `fork:fluxer_api/src/api/`, `pkg/` = `fork:packages/`.
- The upstream checkout differs from the fork in these files (it has no `ProfileBadgeSettings`
  and an older uploader). It was compared, not used: the fork is what the instance runs.
- Client paths are relative to `origin/settings` at `b32183236`.

Evidence: every claim about the original or the client was read in the source at those
commits. Line numbers are approximate (±2); an implementer re-reads the file before relying
on a value. Things nobody could verify without a machine or a server are marked
*(unverified)* and listed again in §14. Nothing was built or run to write this document, and
no instance was contacted.

---

## 0. Decided

Charles, 2026-12-06 **[Charles]**: build #1092. A member can give themselves, per community,
a nickname, an avatar, a banner, a bio, pronouns and an accent colour from Flaxative, where
the original has it (Settings → Profile, "Profile type").

### Six findings that change the picture (read before §5)

1. **Flaxative already shows community profiles; it only cannot edit them.**
   - The popout and the full profile apply the member's bio, pronouns, banner and accent
     colour over the user's, and honour `AVATAR_UNSET` and `BANNER_UNSET`
     (`crates/flaxative-core/src/selectors/profile.rs:5-11, 304, 794-842`).
   - `media_urls::member_avatar` and `member_banner` exist
     (`crates/flaxative-core/src/media_urls.rs:356, 478`), and the member list draws the
     community banner (#1414 part 1).
   - So this work is the form, one request, and keeping the caches right.
2. **The request is one `PATCH /guilds/{g}/members/@me`, and the member answer lacks two of
   its fields.** The answer is the member (`nick`, `avatar`, `banner`, `accent_color`,
   `profile_flags`; `api/guild/GuildModel.ts:131-139`). The bio and the pronouns are only in
   `guild_member_profile` of `GET /users/{id}/profile?guild_id=`
   (`api/user/UserMappers.ts:263-285`). The form is therefore filled from the profile
   answer, and after a save its texts are the ones just sent (the original does the same,
   `createOptimisticGuildMemberProfile`, `MyProfileTab.tsx:174-189`).
3. **The server drops what the account may not set, without an error.**
   - Without `feature_per_guild_profiles` it ignores `avatar`, `banner`, `bio` and
     `accent_color` (`api/guild/services/member/GuildMemberOperationsService.ts:720-741`).
   - `nick`, `pronouns` and `profile_flags` are always taken (`:742-744, 831-846`).
   - A `nick` without `CHANGE_NICKNAME` is ignored too (`:263-268`).
   - So the client must disable what would be dropped, or the form would say "saved" and
     show the old values.
4. **The original sends `nick` with every save, and a timed-out member's `nick` is refused**
   (`:297-299`, `CommunicationDisabledError`). In the original a timed-out member cannot save
   any change to their community profile. Flaxative sends only what changed (§5.6), so only a
   nickname change is refused.
   *(Changed since for `avatar`: §18.)*
5. **"Use custom image" for the avatar is greyed in the original without
   `feature_animated_avatar`** (`MP/my_profile_tab/AvatarUploader.tsx:346-350`), although the
   server takes a still community avatar from anyone with per-community profiles. This
   design does not copy that (§5.4, §15 Q3).
6. **"Edit community profile" already exists in Flaxative and opens something else.** The
   guild menu's row opens a sheet with the fork's name banner and name font
   (`crates/flaxative-core/src/menus/guild.rs:52-62`,
   `crates/flaxative-ui/src/screens/main/modals/community_profile.rs`), only on a server with
   member cosmetics. In the original the row opens Settings → Profile with the community
   selected (`app/ui/action_menu/items/GuildMenuItems.tsx:83-99`). §5.9 says how the two
   meet.

## 1. Goal

On Settings → Profile, a "Profile type" selector chooses "Global profile" or one of the
user's communities. With a community chosen, the page edits that community's profile:

- **Community nickname** (the same value the member menu's "Change nickname" edits);
- **Pronouns**;
- **Avatar** and **Banner**, each with three modes: "Use global profile", "Use custom
  image", "Don't show";
- **Accent color**;
- **About me** (the bio).

It keeps what the global page has: the live preview card, the "You have unsaved changes."
bar with "Reset" and "Save changes", the guard, the source picker with the GIF provider, and
the crop step for still and animated images. Saving sends one request and shows "Community
profile updated". Everyone else sees the change at once, in Flaxative and in the web app.

### Non-goals

- **Any change on the server**, and turning `feature_per_guild_profiles` on for an instance
  (an instance setting, outside this repo).
- **Editing someone else's community profile.** The server has no such thing; moderators
  change nicknames in the member menu, as today.
- **The rich bio editor** (emoji picker, mention completion). The community bio is the plain
  field the global one is (#1098).
- **Moving the name banner and name font into Settings → Profile.** They stay in their sheet
  (§5.9, §15 Q2).
- **A per-community time zone, badges or username.** The original has none.
- **The mention preference** (`mention_flags`), which travels on the same endpoint and is
  edited elsewhere.

## 2. Acceptance

Charles's checklist is `docs/acceptance/community-profiles.md`, written by the last task. In
short, on the real instance with a web client open on a second account:

1. Settings → Profile shows "Profile type" above the form, on "Global profile". The list has
   his communities with their icons, in the order of the rail, and can be searched.
2. He chooses a community: the title becomes "Profile customization for <name>", the line
   under the selector says he is editing his per-community profile, and the form shows what
   that community has now. The username, display name, local time, badges, community tag and
   name style are not shown.
3. He sets a nickname, pronouns, a bio and an accent colour and saves: "Community profile
   updated", the bar goes. The second account sees the nickname in that community's member
   list and chat, and the bio, pronouns and colour in his popout there; in another community
   his global profile is unchanged.
4. Avatar: "Use custom image" opens the source picker; he picks a picture, crops it, saves.
   Both clients show it in that community only. "Don't show" gives the default avatar there;
   "Use global profile" brings his global avatar back. The same for the banner ("Don't show"
   leaves the accent colour only).
5. With unsaved changes, the selector is greyed and another tab, the close button and Escape
   flash the bar red.
6. In a community where he may not change his nickname, the field is greyed with "You can't
   change your nickname here"; everything else works.
7. On an instance without per-community profiles (or with the devserver's
   `community_profile_off` scenario): the notice of §3.5 shows; nickname, pronouns, "Use
   global profile" and "Don't show" work; the rest is greyed.
8. The guild menu's "Edit community profile" leads to that community's profile page (§5.9).
9. A change made in the web app while the page is open and clean appears in the form; while
   it is dirty, the fields he touched keep his text.
10. The log contains neither the bio, nor the nickname, nor a path of a picked file, nor
    base64.

The automated acceptance test (§10) covers 1–9 against the devserver and asserts 10.

## 3. The original, pinned down

### 3.1 The selector (`MP/my_profile_tab/ProfileTypeSelector.tsx`)

- A `Combobox` labelled "Profile type" (`PROFILE_TYPE_DESCRIPTOR`,
  `app/user/utils/UserMessageDescriptors.ts:688`), searchable (the combobox default,
  `app/ui/components/form/FormCombobox.tsx:147`).
- Options: "Global profile" (`:683`) first, then every guild of `Guilds.getGuilds()` with its
  name and icon (`ProfileTypeSelector.tsx:24-31`). A guild without an icon shows its acronym
  in a dark disc. The picture is 28 px round; the label is 14.4 px
  (`ProfileTypeSelector.module.css:17-58`).
- **Disabled while there are unsaved changes** (`MyProfileTab.tsx:792-797`), drawn at half
  opacity.
- With a community selected, under it (14 px, muted, 8 px above): "You are editing your
  per-community profile. This profile will only be visible in this community and will
  override your global profile." (`ProfileTypeSelector.tsx:91-98`).
- The selection is the tab's own state. It starts at the `initialGuildId` the settings were
  opened with, else at the global profile (`MyProfileTab.tsx:224`).

### 3.2 The page with a community selected (`MP/MyProfileTab.tsx`)

| Part | Rule | Where |
|---|---|---|
| Title | "Profile customization for {selectedGuildName}" | `:121-124, 800-804` |
| Loading | a spinner in place of the form and the preview while the profile is fetched | `:308-320, 820-827` |
| Hidden | the username row, "Display name", the local time, the "Badges" section, the Operator Pass sections | `:833, 863, 888, 1008-1020` |
| Community nickname | text, max 32, placeholder the user's display name; footer "This nickname will only be visible in this community", or "You can't change your nickname here" and disabled without `CHANGE_NICKNAME` | `:840-862, 146-153, 248-250` |
| Pronouns | as global: text, max 40 | `:877-887` |
| Notice | when `feature_per_guild_profiles` is off (§3.5) | `:902-904` |
| Avatar | the three modes (§3.3) | `:905-918` |
| Banner | the three modes (§3.3) | `:919-934` |
| Accent color | as global; filled with the community's colour, else the global one | `:337, 936-947` |
| Bio | as global; its placeholder is the global bio when there is one | `:948-974` |
| Preview | the profile card for that community, with the nickname as the name | `:981-1002` |
| Toast | "Community profile updated" | `:93-96, 540` |

The fetch is `GET /users/{own id}/profile?guild_id={g}` (`app/user/commands/UserProfileCommands.tsx:59-64`;
the issue's `@me` is the same route). The form has values only once that answer has a
`guild_member_profile` (`MyProfileTab.tsx:333`). The server sends one whenever the user is a
member of the guild (`api/user/UserMappers.ts:263-285`).

### 3.3 The image modes (`ProfileAssetCustomizationStateMachine.ts`, the uploaders)

| Mode | Name | Avatar description | Banner description |
|---|---|---|---|
| `inherit` | "Use global profile" | "Show your global profile avatar in this community" | "Show your global profile banner in this community" |
| `custom` | "Use custom image" | "Upload a custom avatar for this community" | "Upload a custom banner for this community" |
| `unset` | "Don't show" | "Show default avatar, ignoring your global profile" | "Show accent color only, ignoring your global profile" |

(`UserMessageDescriptors.ts:663-675`, `AvatarUploader.tsx:30-42, 337-357`,
`BannerUploader.tsx:52-70, 133-152`.)

- **The mode the server has** (`createProfileAssetRemoteStateFromFlags`, `:107-126`): `unset`
  when the member's flag is set; else `custom` when the member has a hash; else `inherit`.
  The flags are `GuildMemberProfileFlags.AVATAR_UNSET = 1` and `BANNER_UNSET = 2`
  (`pkg/constants/src/GuildConstants.ts:69-72`).
- **Choosing "Use custom image" opens the source picker and changes nothing yet.** The mode
  becomes `custom` only when a picture comes back (`AvatarUploader.tsx:358-367`).
- In `custom` mode, "Change avatar" and, when there is a picture, "Remove avatar" show under
  the radios. "Remove" goes back to `inherit` (`:375-410`). The banner is the same
  (`BannerUploader.tsx:303-330`).
- "Use custom image" is disabled for the avatar without `feature_animated_avatar`
  (`AvatarUploader.tsx:349`) and for the banner without `feature_animated_banner`
  (`BannerUploader.tsx:144`).
- **What is sent** (`getProfileAssetUploadPatch`, `:265-272`): a new picture as its `data:`
  URI; `null` when the mode changed to `inherit` or `unset`; nothing otherwise.
- **The flags** (`MyProfileTab.tsx:471-477, 489`): `AVATAR_UNSET` when the avatar mode is
  `unset`, `BANNER_UNSET` when the banner's is, sent as `profile_flags`, `null` when zero.

### 3.4 The save (`MyProfileTab.tsx:466-541`)

- `PATCH /guilds/{g}/members/@me` (`app/member/commands/GuildMemberCommands.ts:97-106`) with
  `bio`, `pronouns`, `accent_color`, `nick`, `profile_flags` every time, and `avatar` /
  `banner` by §3.3.
- **The accent colour is stored only when it differs from the global one**: equal to it,
  `null` is sent (`:469-470`).
- Afterwards the own cached profile for that guild is dropped (`:496-498`), and the form's
  clean values become the member answer's picture state plus the texts sent (`:499-539`).

### 3.5 The server (`api/guild/services/member/GuildMemberOperationsService.ts`)

- Schema (`pkg/schema/src/domains/guild/GuildRequestSchemas.ts:132-171`): `nick` 1–32 (a
  blank one is `null`), `avatar` and `banner` base64 images, `bio` 1–320, `pronouns` 1–40,
  `accent_color` a colour, `profile_flags` the two bits; every member optional and nullable
  (`MyGuildMemberUpdateRequest`).
- A profile change needs the account tier that may customise profiles and an account that
  is not limited (`:717-720`).
- `feature_per_guild_profiles` (default 0, `pkg/limits/src/LimitDefaults.ts:56`) off:
  `avatar`, `banner`, `bio`, `accent_color` are dropped silently (finding 3). The original
  then shows, on a self-hosted instance: "Customizing your avatar, banner, accent color, and
  bio for individual communities is not enabled on this instance. Community nicknames and
  pronouns are available for everyone." (`MP/my_profile_tab/PerGuildPremiumUpsell.tsx:13-19`),
  disables the two upload buttons, the colour and the bio, and draws the last two at half
  opacity (`MyProfileTab.tsx:739-740, 936, 948`).
- Rate limits, each 25 per 30 minutes per guild and member: avatar, banner, bio, accent
  colour, pronouns. The refusal is a validation error on that field
  (`AVATAR_CHANGED_TOO_MANY_TIMES` and its siblings, `:748-846`).
- The picture's size limit is the account's `avatar_max_size`
  (`api/infrastructure/EntityAssetService.ts:372-378`). **No entitlement is checked for a
  member's picture**: neither `feature_animated_avatar` nor `feature_animated_banner`
  (those checks are in the user's own service only,
  `api/user/services/UserAccountProfileService.ts:300, 332, 354`).
- Events: `GUILD_MEMBER_UPDATE` to the guild; the answer is the member.

### 3.6 Entry points

- The guild menu's and the guild header's "Edit community profile" open the settings on the
  Profile tab with `initialGuildId` (`GuildMenuItems.tsx:83-99`,
  `app/guild/components/popouts/GuildHeaderPopout.tsx:332-349`). They show when the account
  may open the profile editor (`app/user/utils/ProfileEditAccess.ts:8-11`).
- Settings search: `profile-type` ("Profile type"; keywords "Global profile", "Community
  profile", "Per-community profile"; description "Switch between your global profile and
  per-community profiles") and `profile-community-nickname` ("Community nickname"; keywords
  "Nickname", "Profile nickname", "Per-community profile"; description "Change your nickname
  for a community profile")
  (`app/user/components/settings_utils/search_index/MyProfileIndex.ts:93-112, 208-233`).

### 3.7 Gates

A locked account (unclaimed, email not confirmed, limited) disables the whole form, the
radios included (`disableModeSelection`, `MyProfileTab.tsx:912, 926`). With the email not
confirmed the section's line is "Confirm your email before editing this community profile.
You can still preview it here." (`:105-108`).

## 4. What Flaxative has (inventory)

| Area | What is there | Where |
|---|---|---|
| Member model | `GuildMember.{nick, avatar, banner, accent_color, profile_flags}` | `crates/fluxer-proto/src/models/guild.rs:213-251` |
| Profile model | `UserProfileResponse.{guild_member, guild_member_profile}`; `GuildMemberProfile.{bio, pronouns, banner, accent_color}` | `crates/fluxer-proto/src/models/profile.rs:26-48, 123-133` |
| Request | `MemberUpdateRequest` with `nick`, `roles` and the timeout only; its `Debug` prints the nickname | `crates/fluxer-proto/src/models/moderation.rs:22-49` |
| API | `update_own_member(guild, &MemberUpdateRequest)` (plain errors, no field paths); `update_profile` keeps field paths | `crates/fluxer-api/src/moderation.rs:51-63`, `users.rs:53-62` |
| Own nickname | "Change nickname" in the member menu: `ApiRequest::UpdateOwnMember`, `ApiResult::OwnMemberUpdated`; allowed with `CHANGE_NICKNAME` while not timed out | `crates/flaxative-core/src/effect.rs:929-934`, `admin/members.rs:1792-1795`, `admin/perms.rs:36, 244` |
| Profile cache | `Profiles` keyed by `(user, guild)`, 60 s; forgets the own user on `ProfileSaved` and `USER_UPDATE`; **does not forget on `GUILD_MEMBER_UPDATE`** | `crates/flaxative-core/src/profiles.rs:39, 226-240, 479, 500-530` |
| Fetch | `ApiRequest::FetchProfile { user_id, guild_id }` → `ApiResult::Profile { user_id, guild_id, profile }` | `effect.rs:372-377`, `profiles.rs:432-446` |
| Display | community overrides and the unset flags in the popout and the full profile | `crates/flaxative-core/src/selectors/profile.rs:54-56, 304, 794-842` |
| Global form | `ProfileEdit { form: Option<Form<ProfileDraft>>, flash, write, notice, errors, … }`; `Form::{saved, resync, failed}`; `ImageValue::{Server, Picked}`; only changed members sent | `crates/flaxative-core/src/profile_edit/{mod.rs:38-56, form.rs:84-135, 339-411}`, `admin/form.rs:21-140, 266` |
| Image checks | size, media type, animated needs the grant, banner needs its grant | `profile_edit/images.rs:58-82` |
| Limits | `ProfileLimits { avatar_max, animated_avatar, banner, bio_max }`; **no `feature_per_guild_profiles`** | `profile_edit/limits.rs:30-80`, `crates/fluxer-proto/src/limits.rs:41-48, 175-180` |
| Guard | tab switch and close flash the bar while the global form is dirty | `profile_edit/form.rs:193-208`, `crates/flaxative-core/src/app.rs:575-579` |
| Selectors | `page`, `bar`, `preview` (the own popout without a guild, the draft over it) | `crates/flaxative-core/src/selectors/profile_edit.rs:406-510` |
| Page | the form rows, the source picker with the GIF provider, the round and 17:6 crop steps, the animated crop, the preview's pictures, the "Community tag" section, the "Name style" card | `crates/flaxative-ui/src/screens/settings/profile.rs` (2000 lines) |
| Widgets | `form::radio_group` (**no disabled option**); `form::select`, searchable, whose entries take an SVG icon only | `crates/flaxative-ui/src/widgets/form.rs:142-176, 185-300` |
| Search index | the Profile panel's rows; neither "Profile type" nor "Community nickname" | `crates/flaxative-ui/src/screens/settings/search.rs:280-296` |
| Runtime | `profile_rt::perform` for `UpdateProfile`: reads picked files, builds `data:` URIs | `apps/flaxative/src/profile_rt.rs` |
| Guild menu | "Edit community profile" → `OpenCosmeticsPicker`, only with member cosmetics | `crates/flaxative-core/src/menus/guild.rs:52-62` |
| Devserver | `PATCH …/members/@me` takes `nick` and the moderation fields only; `GET /users/{id}/profile` answers `guild_member_profile` from fixtures; `profile_edit.rs` stores user pictures | `crates/fluxer-devserver/src/{moderation.rs:1-12, http.rs:3254-3290, profiles.rs:1-10, 118-126, profile_edit.rs}` |
| Parity | `profile-type`, `profile-community-nickname` are `planned`, owner `"20"`; rows 2, 6, 14 are `later (20)` | `docs/parity/settings.toml:947-963`, `docs/parity/profile.md` |

## 5. The design

### 5.1 The scope

The Profile tab has a **scope**: `Global` (the default) or `Community(guild)`. It is store
state, in `ProfileEdit`, so that the guard, the bar and the save all read one thing.

- **Choosing a scope** is refused while a form is dirty or a save is out: the bar flashes,
  as for a tab switch. The selector is also drawn disabled then (§3.1).
- **Choosing a community** the user is not in does nothing.
- **Leaving the tab or the settings with nothing unsaved** puts the scope back to `Global`
  and drops the community's form, as the original's tab state does. A dirty community draft
  waits, with its scope, and shows again with the bar when the tab next opens (the global
  form's rule, Profile spec §13 D5).
- **Leaving the community** (kicked, banned, left, the community deleted) while it is the
  scope puts the scope back to `Global` and drops the draft, dirty or not.
- **Logging out** drops everything.

### 5.2 Loading

Choosing a community asks for `GET /users/{me}/profile?guild_id={g}` **afresh**, not from
the 60-second cache **[our call]**: a form must start from what the server has now. Until
the answer comes the page shows a spinner in place of the form and the preview. The answer
also goes into the cache, as any profile answer does.

- An answer without `guild_member` or `guild_member_profile`, or a failure, shows "Your
  community profile couldn't be loaded." with "Try again" (Flaxative's own words; the
  original logs the error and shows an empty form, `MyProfileTab.tsx:314`).
- An answer for another community than the scope is ignored by the form.

### 5.3 The fields

The community form is `Form<CommunityDraft>`, the same form machine as the global one.

| Field | Filled with | Edit rule | Sent as (only when changed) |
|---|---|---|---|
| `nick` | `guild_member.nick`, empty when none | cut at 32 UTF-16 units; disabled unless the user may change their own nickname (the existing rule: `CHANGE_NICKNAME` and not timed out) | `nick`: trimmed, `null` when empty |
| `pronouns` | `guild_member_profile.pronouns` | cut at 40 | `pronouns`: trimmed, `null` when empty |
| `bio` | `guild_member_profile.bio` | cut at `min(max_bio_length, 320)`; disabled without per-community profiles | `bio`: trimmed, `null` when empty |
| `accent_color` | the community's colour, else the global one (§3.2) | 24 bits; `None` is the default; disabled without per-community profiles | `accent_color`: `null` when equal to the global colour, else the value (§3.4) |
| `avatar` | `Unset`, `Custom(Server(hash))` or `Inherit` (§3.3) | §5.4 | `avatar` and `profile_flags` (§5.6) |
| `banner` | the same, from `guild_member.banner`, else `guild_member_profile.banner` | §5.4 | `banner` and `profile_flags` |

Dirty is judged after trimming the three texts, as on the global form. An empty community
bio or pronouns means "use the global one"; the bio's placeholder is the global bio when
there is one (§3.2), else the global form's placeholder.

The bio is cut at 320 even where the instance allows a longer global bio, because the member
schema is fixed at 320 (§3.5) **[our call]**.

### 5.4 The image modes

```rust
pub enum AssetChoice { Inherit, Custom(ImageValue), Unset }   // ImageValue: Server(hash) | Picked(file)
```

- **"Use global profile"** → `Inherit`. **"Don't show"** → `Unset`. Both are always
  available (the server always takes the flags, finding 3).
- **"Use custom image"** opens the source picker (upload, or the GIF provider where the
  instance has GIFs) and then the crop step, exactly as the global page does: round for the
  avatar, 17:6 for the banner, animated images frame by frame. The draft becomes
  `Custom(Picked(file))` when the picture comes back and the store's checks pass
  (`images::check`: the size, the type, an animated avatar needs `feature_animated_avatar`).
  Cancelling leaves the mode where it was.
- In `Custom`, "Change avatar" / "Change banner" and "Remove avatar" / "Remove banner" show
  under the radios; "Remove" is `Inherit`.
- **When "Use custom image" can be chosen:**
  - the avatar: with per-community profiles. **Not** tied to `feature_animated_avatar`
    **[our call]** (finding 5, §15 Q3);
  - the banner: with per-community profiles and `feature_animated_banner`, the key the
    original and the global page use for any banner.
  - A greyed option stays selected if it is what the server has.
- A refused picture shows the global page's alert ("Couldn't upload avatar", …) and leaves
  the draft alone.

`form::radio_group` gains disabled options for this (§9.3).

### 5.5 Without per-community profiles on the instance

`limits::per_guild_profiles(session)` resolves `feature_per_guild_profiles` with the
account's traits, off without a limit document. When off (the avatar's part is replaced by
§18):

- the notice of §3.5 shows between Pronouns and Avatar, as a warning alert;
- "Use custom image" is greyed for both pictures, and so are "Change …" and "Remove …";
- the accent colour and the bio are disabled and drawn at half opacity;
- the nickname, the pronouns, "Use global profile" and "Don't show" work.

The page is offered all the same, because the nickname and the pronouns are "available for
everyone". Nothing the server would drop can become dirty, so "saved" always means saved.

### 5.6 The save

One `ApiRequest::UpdateOwnMemberProfile { guild_id, patch, avatar, banner }`, answered with
`ApiResult::OwnMemberProfileSaved { guild_id, member }`.

- **Only changed members travel** **[our call]** (the global form's D1). This is also what
  lets a timed-out member save their bio (finding 4).
- A picture choice that changed and is not a new picture sends `null` for that picture
  (§3.3). A new picture is the request's file; the runtime fills the member with its `data:`
  URI.
- `profile_flags` travels when the flags the draft implies differ from the server's: bit 1
  for an `Unset` avatar, bit 2 for an `Unset` banner, `null` when zero.
- Nothing is sent while a save is out or the form is clean.

**Saved.** The form settles (`Form::saved`) on: the member answer's nickname, pictures and
flags; the bio and pronouns just sent (finding 2); the colour shown. `Profiles` forgets the
own profile for that guild. The toast "Community profile updated" shows.

**Failed.** The draft stays. A validation refusal naming `nick`, `pronouns`, `bio`,
`accent_color`, `avatar` or `banner` shows under that field (the rate limits of §3.5 arrive
this way); anything else in the bar, with the global form's texts
(`profile_edit::refusal_text`).

### 5.7 Changes from elsewhere

- **`GUILD_MEMBER_UPDATE` for the own member of the scoped community** that is not the echo
  of this client's save: the member's fields are resynced (`Form::resync`: a clean form
  follows, a dirty one keeps the touched fields), and the profile is asked for again for
  the bio and the pronouns, which the event does not carry **[our call]**.
- **`USER_UPDATE`**: the global accent colour may have changed, so the colour the form
  counts as the server's is rebuilt and resynced.
- **`GUILD_MEMBER_UPDATE` for anyone, in any guild**: `Profiles` forgets that member's
  profile for that guild **[our call]**. Today a popout opened within a minute of a change
  shows the old bio. (The original keeps its cache until it expires.)

### 5.8 The preview

The profile card of the popout for `(me, guild)`, with the draft over it, showing **what
others will see in that community once saved** **[our call]**:

- the name is the nickname, else the global display name;
- pronouns and bio: the draft's, else the global ones when the draft's are empty;
- the avatar: the picked picture, else the community's, else (`Inherit`) the global one,
  else (`Unset`) the default avatar;
- the banner: the same, with `Unset` leaving the accent colour only;
- the accent colour: the draft's.

Its buttons do nothing, as on the global page.

### 5.9 Entry points **[our call]** (§15 Q2)

- **The guild menu's "Edit community profile"** now shows on every server, as in the
  original.
  - On a server **without** member cosmetics it opens Settings → Profile with that community
    as the scope (`UserAction::OpenCommunityProfile(guild)`).
  - On a server **with** member cosmetics it keeps opening the sheet (name banner, name
    font). The sheet gains, above its sections, one row: the line "Nickname, avatar, banner,
    bio, pronouns and accent color" with the button "Edit in Profile settings", which closes
    the sheet and opens Settings → Profile with that community as the scope. (Flaxative's
    own words; the sheet is Flaxative's own.)
- `OpenCommunityProfile` while a profile form is dirty opens the tab on the waiting draft
  and flashes the bar; the scope does not change.
- The own popout's and the user area's "Edit profile" keep opening the global profile.

### 5.10 What the page hides in a community scope

The username row, "Display name", "Profile local time", the "Badges" section (the tab's
second panel), and Flaxative's own "Community tag" section and "Name style" card: all of
them are global choices. The "Pronouns", "Avatar", "Banner", "Accent color" and "About me"
rows keep their place and order, with "Community nickname" where "Display name" was.

### 5.11 Gates

The global form's gates apply (`selectors::profile_edit::gates`): a locked account disables
every control of the community form, the radios and the selector's community entries
excepted (he can still look). With the email not confirmed the section's line is the
community wording of §3.7.

## 6. Protocol

### 6.1 `PATCH /guilds/{g}/members/@me`

A new request type, `fluxer_proto::models::MemberProfilePatch`, beside `MemberUpdateRequest`
(which keeps serving the member menu and moderation):

```rust
pub struct MemberProfilePatch {
    pub nick: Option<Option<String>>,
    pub avatar: Option<Option<String>>,        // a data: URI, or null
    pub banner: Option<Option<String>>,
    pub bio: Option<Option<String>>,
    pub pronouns: Option<Option<String>>,
    pub accent_color: Option<Option<u32>>,
    pub profile_flags: Option<Option<u32>>,
}
```

`None` is absent, `Some(None)` is `null`. Its `Debug` shows lengths, never a text or a
`data:` URI, as `UserPatch` does. Constants: `MEMBER_AVATAR_UNSET = 1`,
`MEMBER_BANNER_UNSET = 2`, `MEMBER_BIO_MAX = 320`, `MEMBER_PRONOUNS_MAX = 40`; limit key
`FEATURE_PER_GUILD_PROFILES` with default `0`. `selectors::profile` uses the two flag
constants from here.

`fluxer-api`: `update_own_member_profile(guild, &MemberProfilePatch) -> Result<GuildMember>`,
never repeated, keeping the field paths of a validation refusal (`ApiError::Invalid`), as
`update_profile` does.

### 6.2 What comes back

The member (§0 finding 2), then `GUILD_MEMBER_UPDATE` on the gateway. The store's member
list takes both as it takes a nickname change today.

## 7. Privacy

- No nickname, bio, pronouns, file name, path or base64 in a log, a `Debug` output or
  `--record` output. Every new type's `Debug` shows lengths (`TextLen`), a picked file only
  as its `FileRef`.
- Pictures are sent as `data:` URIs so that `--record` redacts them, as the global save.
- The previews of picked files stay in the UI; they never enter the store.
- The GIF provider is contacted only when the user opens "Choose a GIF", as on the global
  page.

## 8. Architecture

```
fluxer-proto        MemberProfilePatch, the flag constants, FEATURE_PER_GUILD_PROFILES
fluxer-api          update_own_member_profile
        ▲
apps/flaxative      profile_rt: UpdateOwnMemberProfile → reads the picked files, data: URIs,
                    one PATCH → ApiResult::OwnMemberProfileSaved
        │ CoreEvent::Api(..)                  ▲ Effect::Api(..)
        ▼                                     │
flaxative-core      profile_edit::community: scope, CommunityDraft, AssetChoice, the reducer
                    profile_edit::limits::per_guild_profiles
                    selectors::profile_edit: scope_row, community page, bar, preview
                    profiles: forget on GUILD_MEMBER_UPDATE and on the save
                    menus::guild: the row on every server; OpenCommunityProfile
flaxative-ui        widgets::form: radio options that can be disabled; select entries with a picture
                    screens/settings/profile.rs: the selector and the community form
                    modals/community_profile.rs: the sheet's row
fluxer-devserver    the profile members of PATCH …/members/@me, the profile answer, the pictures
```

No new crate and no new dependency.

### 8.1 Core state

```rust
// profile_edit/community.rs
pub enum ProfileScope { Global, Community(Snowflake) }            // Default: Global
pub enum AssetChoice { Inherit, Custom(ImageValue), Unset }
pub enum AssetMode { Inherit, Custom, Unset }
pub struct CommunityDraft {
    pub nick: String, pub pronouns: String, pub bio: String,
    pub accent_color: Option<u32>,
    pub avatar: AssetChoice, pub banner: AssetChoice,
}
pub enum CommunityLoad { Loading(EffectId), Ready, Failed }
pub struct CommunityEdit {
    pub guild_id: Snowflake,
    pub load: CommunityLoad,
    pub form: Option<Form<CommunityDraft>>,
    pub write: Option<EffectId>,
    pub errors: CommunityFieldErrors,     // nick, pronouns, bio, accent_color, avatar, banner
    pub notice: Option<ImageNotice>,
}
// ProfileEdit gains:
pub scope: ProfileScope,
pub community: Option<CommunityEdit>,
```

Actions, appended: `ProfileAction::SelectScope(ProfileScope)`,
`ProfileAction::Community(CommunityField)` with `Nick(String)`, `Pronouns(String)`,
`Bio(String)`, `AccentColor(Option<u32>)`, `AvatarMode(AssetMode)`, `BannerMode(AssetMode)`,
`Avatar(FileRef)`, `Banner(FileRef)`, and `ProfileAction::RetryCommunity`;
`UserAction::OpenCommunityProfile(Snowflake)`. `AvatarMode(Custom)` does nothing in the store
(the picture's arrival is `Avatar(file)`). `Reset`, `Save` and `DismissNotice` act on the
form of the scope.

The reducer needs to know the user's guilds and whether they may change their nickname, so
the store's call passes the guilds and the permission answer it already computes for the
member menu.

### 8.2 UI

The page's view branches on the scope after the selector. The uploaders, the source picker,
the crop steps, the GIF download and the previews are the global page's code, told which
form the picture is for (the `Outcome` that edits a field carries the scope's action). The
radio rows are new.

## 9. The pieces, one by one

### 9.1 Strings, word for word

Each a `pub const` beside its widget or selector, its doc comment naming the original's
file:line:

"Profile type"; "Global profile"; "You are editing your per-community profile. This profile
will only be visible in this community and will override your global profile."; "Profile
customization for {name}"; "Community nickname"; "This nickname will only be visible in this
community"; "You can't change your nickname here"; "Use global profile"; "Use custom image";
"Don't show"; the six mode descriptions of §3.3; "Customizing your avatar, banner, accent
color, and bio for individual communities is not enabled on this instance. Community
nicknames and pronouns are available for everyone."; "Community profile updated"; "Confirm
your email before editing this community profile. You can still preview it here."; the
search texts of §3.6.

Flaxative's own: "Your community profile couldn't be loaded."; "Try again" (the existing
constant); "Nickname, avatar, banner, bio, pronouns and accent color"; "Edit in Profile
settings".

### 9.2 The selector

`form::select` with "Global profile" first and then the user's communities in the order of
the rail (`selectors::sidebar::guild_order`) **[our call]**: the original lists its guild
store's order *(unverified what that is)*. Each community entry has its icon, or its acronym
on a dark disc, 28 px round. The entries search by name. Disabled (half opacity, no list)
while a form is dirty or a save is out.

### 9.3 Widgets

- `form::radio_group` takes, per option, whether it is disabled; a disabled option is drawn
  greyed and cannot be picked. Existing callers pass none disabled and their goldens do not
  change.
- `form::Choice` takes a picture: a loaded image handle or an acronym, drawn round at 28 px
  before the label, in the field and in the list. The SVG icon stays for the voice regions.

### 9.4 The devserver

`PATCH /guilds/{g}/members/@me` answers the profile members as §3.5 says: the schema's
limits; the tier and limited-account refusals; `feature_per_guild_profiles` off drops the
four members silently; `nick` without `CHANGE_NICKNAME` is dropped silently, and refused for
a timed-out member; the five rate limits; the size limit; an unreadable picture refused; the
flags stored; hashes made by the shared image helper (`a_` for a GIF); `GUILD_MEMBER_UPDATE`
sent; the member answered. `GET /users/{id}/profile?guild_id=` reflects the stored values in
`guild_member` and `guild_member_profile`, and the media routes for a member's avatar and
banner serve the uploaded bytes. Scenarios: `community_profile` (per-community profiles,
banners and animated avatars granted; two communities, one without `CHANGE_NICKNAME`) and
`community_profile_off`.

## 10. Testing

Every test uses the devserver or fixtures. No test contacts an instance.

| Layer | How |
|---|---|
| `fluxer-proto` | `MemberProfilePatch` serialises absent, `null` and a value for each member; the request fixture of the original's wire shape; `Debug` hides the texts and the URIs; `default_limit("feature_per_guild_profiles") == 0`. |
| `fluxer-api` | against a local stub: the path and method; never repeated; a validation refusal keeps its field paths; a 429 is `RateLimited`. |
| `fluxer-devserver` | one case per rule of §9.4, with the server's error codes; the profile answer and the pictures after a change; the event. |
| `flaxative-core`, draft | filling from every combination of flag and hash; each edit rule and cut; dirty after trimming; the accent colour's `null` rule; the request for every transition between the three choices of each picture; the flags. Property test: the request holds a member if and only if the draft differs from the server's value in it, and applying the request to a model of the server gives the draft. |
| `flaxative-core`, reducer | scope selection refused while dirty or saving (flash); the fetch, its answer, its failure and "Try again"; an answer for another guild ignored; save, saved (texts from the request, `Profiles` forgets, the toast), failed (field errors, bar error); the guard with a dirty community form; `OpenCommunityProfile` clean and dirty; leaving the tab clean resets the scope, dirty keeps it; leaving the community; logout; the own `GUILD_MEMBER_UPDATE` resync and refetch; `USER_UPDATE` and the colour; without per-community profiles the four fields cannot become dirty; without `CHANGE_NICKNAME`, or timed out, the nickname cannot. |
| `flaxative-core`, selectors | the scope row (order, disabled); the community page for each load state; the bar for either scope; the preview's fallbacks of §5.8, one case each; the guild menu's row with and without cosmetics. |
| Runtime | `apps/flaxative/tests`: `UpdateOwnMemberProfile` against the devserver with a picked PNG and a picked GIF: the stored bytes are the file's; a file that cannot be read fails before anything is sent. |
| Acceptance | `apps/flaxative/tests/community_profile_acceptance.rs` (`devserver` feature): items 1–9 of §2 from user actions to the devserver's state and back, and the captured log of the whole run holds no nickname, bio, path or base64. |
| UI | model tests of the page per scope and state (texts, which rows show, which controls are disabled, the messages each control sends); the radio and select widgets; the sheet's row; the search index. Golden images (§11). |

## 11. Screenshot scenes

New goldens in `crates/flaxative-ui/tests/screenshots.rs`, registered in
`screenshot_suite.rs` (a `COMMUNITY_PROFILE_SCREENS` list), with a row each in
`docs/screenshots/README.md`, drawn on lavapipe in the CI image. Every picture in them is a
generated pattern.

| Golden | Shows |
|---|---|
| `settings_profile_type` | the global page with the selector above it, on "Global profile" |
| `settings_profile_type_open` | the list open: "Global profile", a community with an icon, one with an acronym |
| `settings_profile_community` | a community's page, clean: nickname, pronouns, the two radio groups, colour, bio, the preview; `light_` twin |
| `settings_profile_community_dirty` | the bar, the selector greyed, a picked avatar in "Use custom image" with its two buttons, the preview showing it |
| `settings_profile_community_unset` | avatar and banner on "Don't show": the default avatar and the accent colour in the preview |
| `settings_profile_community_not_enabled` | the notice, "Use custom image" greyed twice, colour and bio at half opacity |
| `settings_profile_community_no_nickname` | the nickname greyed with "You can't change your nickname here" |
| `settings_profile_community_loading` | the spinner |
| `settings_profile_community_failed` | "Your community profile couldn't be loaded." with "Try again" |
| `settings_profile_community_narrow` | stacked, the preview under the form |
| `community_profile_sheet_link` | the sheet with its new row and button |

No existing golden changes except `settings_profile*` of the Profile plan, which gain the
selector above the form; the task that adds it redraws those and says so.

## 12. Parity

Rows updated by the plan's last task:

| File | Row | To |
|---|---|---|
| `docs/parity/profile.md` | Form (2), "Profile type" | done, with the goldens `settings_profile_type*` |
| `docs/parity/profile.md` | Form (6), "Community nickname" | done |
| `docs/parity/profile.md` | Form (14), the image modes | done; Changed: the avatar's custom mode does not need animated avatars (§13) |
| `docs/parity/settings.toml` | `profile-type`, `profile-community-nickname` | `done`, owner unchanged, the note naming the page and the tests |
| `docs/parity/serveradmin.md:96`, `dailyuse.md:111` | Guild menu, "Edit community profile" (`later (10)`) | done on every server, with where it leads (§5.9) |
| `docs/parity/member-cosmetics.md:34, 56` | the row shown only with the capability; the sheet | the row on every server; the sheet's new row |

New rows in `docs/parity/profile.md`, in a section "The community profile": the page's title
and hidden rows; the notice; the save; the preview; the entry points; the deviations of §13.
`cargo xtask parity-check` stays green; `"20"` is not added to `FINISHED`.

## 13. Deviations from the original (deliberate)

1. **Only changed members are sent**; the original sends five with every save. A timed-out
   member can therefore save everything but a nickname change (finding 4).
2. **"Use custom image" for the avatar does not need animated avatars** (finding 5).
3. **Without per-community profiles, "Use custom image" is greyed.** In the original it can
   be clicked, the picture is uploaded and the server drops it.
4. **The nickname is also greyed while the member is timed out**, with the same footer; the
   original lets the save fail.
5. **The bio is plain text**, cut at 320 (#1098, §5.3).
6. **The form starts from a fresh fetch, and a failed one says so** with "Try again" (§5.2).
7. **The preview shows the global bio and pronouns where the community's are empty** (§5.8).
   What the original's preview shows there was not established *(unverified)*.
8. **A profile is forgotten on `GUILD_MEMBER_UPDATE`** (§5.7).
9. **"Edit community profile" opens the sheet first on a server with member cosmetics**
   (§5.9).
10. **A dirty community draft survives leaving the settings by another route**, as the
    global one does (Profile spec §13 D5).

## 14. Risks and what could not be verified

- **Whether Charles's instance grants `feature_per_guild_profiles`, banners and animated
  avatars** is not known; nothing here contacts it. Acceptance item 1–2 shows it: with the
  notice, only nicknames and pronouns can be set until the instance's limit configuration
  turns the feature on (its admin panel; whether Flaxative's server administration can do it
  was not checked).
- **The server stripping a member's pictures** (`isPremiumSanitized`,
  `api/guild/GuildModel.ts:131-132`) when an account loses the feature: the form would then
  show "Use global profile" for a picture the database still has. Not handled; it reads as
  the server says.
- **A grant removed while a custom picture exists**: moving from "Use custom image" to
  another mode sends `null`, which the server drops when the feature is off; the picture
  would stay. Edge case, left as the server decides.
- **The order of the original's selector** and **the original preview's empty-text
  behaviour** (§9.2, §13.7) *(unverified)*.
- **Unknown bits of `profile_flags`** would be overwritten by a save, as in the original.
  Only two bits exist today.
- **The media proxy's handling of a member's animated banner** was not observed; the
  devserver serves the bytes as uploaded.
- **The redrawn `settings_profile*` goldens**: the selector moves the whole page down by its
  height. A reviewer compares them side by side with the old ones.

## 15. Decisions (recommended answers; Charles may overrule any of them)

The plan builds on the recommended answer of each. None blocks the build.

- **Q1 — Where the community profile is edited** **[our call]**. Recommended: Settings →
  Profile behind the "Profile type" selector, as the original. Alternative: the existing
  "Edit community profile" sheet (smaller, but no preview, no bar, and not where the
  original has it).
- **Q2 — What the guild menu's "Edit community profile" does** **[our call]**. Recommended:
  on a server with member cosmetics it opens the sheet as today, which gains a button to the
  community's profile page; elsewhere it opens that page directly (§5.9). Alternative: the
  row always opens the page, and the name banner and name font move into the page as a
  per-community card (one place for everything; about two more tasks and redrawn cosmetics
  goldens).
- **Q3 — A custom community avatar without animated avatars** **[our call]**. Recommended:
  allowed (a still picture; the server allows it). Alternative: greyed, as the original.
- **Q4 — A custom community banner needs the banner grant** **[our call]**. Recommended:
  yes, as the original and the global page, although the server does not check it for a
  member.
- **Q5 — The page on an instance without per-community profiles** **[our call]**.
  Recommended: offered, with the notice, for the nickname, the pronouns and the two
  non-custom modes (§5.5). Alternative: hide the selector entirely there.
- **Q6 — Only changed members are sent** **[our call]**. Recommended: yes (§5.6).
- **Q7 — The preview shows what others will see** **[our call]** (§5.8).
- **Q8 — The form always loads afresh, and a failure offers "Try again"** **[our call]**
  (§5.2).
- **Q9 — The scope goes back to "Global profile" when the tab is left with nothing
  unsaved** **[our call]** (§5.1), as the original's tab state.
- **Q10 — The selector lists communities in the rail's order** **[our call]** (§9.2).
- **Q11 — The nickname stays in the member menu too.** Recommended: yes; both edit the same
  value.
- **Q12 — The community bio is plain text** **[our call]**, until #1098 gives the global one
  an editor; both then change together.
- **Q13 — A profile is forgotten on any `GUILD_MEMBER_UPDATE`** **[our call]** (§5.7). It
  costs one more request when a popout is opened after a change.
- **Q14 — His run.** Recommended: he runs `docs/acceptance/community-profiles.md` once on
  the real instance with a web client open on a second account (about fifteen minutes).
  Nothing in the build signs in anywhere.

## 16. Sources

The fork at `ba98441b4`: `MP/MyProfileTab.tsx`, `MP/my_profile_tab/{ProfileTypeSelector.tsx,
ProfileTypeSelector.module.css, ProfileAssetCustomizationStateMachine.ts, AvatarUploader.tsx,
BannerUploader.tsx, PerGuildPremiumUpsell.tsx}`, `app/user/components/profile/ProfilePreview.tsx`,
`app/user/commands/UserProfileCommands.tsx`, `app/user/models/Profile.ts`,
`app/user/state/UserProfile.ts`, `app/user/utils/{UserMessageDescriptors,ProfileEditAccess}.ts`,
`app/user/components/settings_utils/search_index/MyProfileIndex.ts`,
`app/member/commands/GuildMemberCommands.ts`, `app/ui/action_menu/items/GuildMenuItems.tsx`,
`app/guild/components/popouts/GuildHeaderPopout.tsx`, `app/ui/components/form/FormCombobox.tsx`,
`api/guild/services/member/GuildMemberOperationsService.ts`, `api/guild/GuildModel.ts`,
`api/user/{UserMappers.ts,services/UserAccountRequestService.ts,services/UserAccountProfileService.ts}`,
`api/infrastructure/{EntityAssetService,AssetEntitlementUtils}.ts`,
`pkg/schema/src/domains/guild/GuildRequestSchemas.ts`, `pkg/constants/src/GuildConstants.ts`,
`pkg/limits/src/LimitDefaults.ts`.

The client at `b32183236`: `crates/fluxer-proto/src/{models/guild.rs,models/profile.rs,models/moderation.rs,limits.rs}`,
`crates/fluxer-api/src/{moderation.rs,users.rs}`,
`crates/flaxative-core/src/{profile_edit/*,selectors/profile.rs,selectors/profile_edit.rs,profiles.rs,admin/form.rs,admin/members.rs,admin/perms.rs,menus/guild.rs,effect.rs,event.rs,app.rs,media_urls.rs}`,
`crates/flaxative-ui/src/{screens/settings/profile.rs,screens/settings/search.rs,screens/main/modals/community_profile.rs,widgets/form.rs}`,
`crates/flaxative-ui/tests/{screenshot_suite.rs,settings_search.rs,form_widgets.rs}`,
`apps/flaxative/src/{profile_rt.rs,admin_rt.rs}`,
`crates/fluxer-devserver/src/{moderation.rs,http.rs,profiles.rs,profile_edit.rs}`,
`docs/parity/{profile.md,settings.toml}`, the Profile spec and plan, issues #1092, #1414.

## 17. As built (Community profiles 13)

What the tasks built where it differs from, or adds to, the text above. The parity rows are
`docs/parity/profile.md` ("The community profile"), the acceptance `docs/acceptance/community-profiles.md`.

- **§6.1, fixtures (Task 1).** The two `member_profile_patch_*` fixtures are written from the
  server's schema, not recorded from an instance; the patch is also checked against the vendored
  OpenAPI document.
- **§6.1, the API (Task 2).** `update_own_member_profile` keeps a refusal's field paths through
  a new plain (non-sudo) executor, `execute_invalid_form_json`, mapping failures as
  `update_profile`'s sudo executor does.
- **§9.4, the devserver (Task 3).** It checks no GIF or banner grant for a member's picture (as
  the server); a patch is applied whole or not at all; the member menu's `{nick}` takes the same
  path. Besides `community_profile` and `community_profile_off` it has small variants for the
  tests: `_restricted`, `_timed_out`, `_unverified`, `_limited`.
- **§8.1, until the reducer (Task 4).** `UpdateOwnMemberProfile` is classified as
  `UpdateOwnMember`; the runtime answered it with 501 until Task 8.
- **§5.6, the save (Task 8).** Both picked files are read before anything is sent; one that
  cannot be read fails the save with nothing sent.
- **§5.7, changes from elsewhere (Tasks 6, 7, 13).** `Profiles` forgets a member's profile on
  `GUILD_MEMBER_UPDATE` and on `OwnMemberProfileSaved`; a popout or modal showing it keeps it and
  asks again. The acceptance test found that telling the echo of the form's own save by "the
  member's fields equal what the form counts as the server's" missed a change made elsewhere to
  only the bio or the pronouns (its `GUILD_MEMBER_UPDATE` carries an unchanged member). Fixed:
  `CommunityEdit::echo_due` is set when a save goes out (the server dispatches the update before
  it answers, so the echo may come first) and cleared by the next own `GUILD_MEMBER_UPDATE` in
  that community, by a failed save, or by a new scope. Only that one update, when it says what
  the form already has, changes nothing; any other asks for the profile again, even with an
  unchanged member, and its answer resyncs the form (a clean form follows, a dirty one is
  rebased under the touched fields). An update while a save is out still does nothing. Covered
  by the reducer tests and `a_change_from_elsewhere`, which now saves a bio and pronouns alone
  from the second client, clean and dirty.
- **§5.9, the guild menu (Tasks 7, 12).** The row is in the rail's and the header's menu (both
  are the same guild menu). The sheet's "Edit in Profile settings" is off while its "Your banner"
  card's upload is on its way (the sheet waits for that answer).
- **§9.2, §11, the page (Tasks 10, 11).** `settings::Panel::Profile` holds the page, the selector
  and the community page so that the page drawn without the store shows the selector too. The
  settings search has "Profile type" and "Community nickname". The multi-line text input gained
  a `faded` state for the disabled bio. A locked account disables every control of the
  community form, the radios included (as the original, §3.7); the selector stays open to look.
- **§10, the acceptance test (Task 13).** It drives the settings screen's messages through the
  real store, runtime and devserver (the plan's "from `UserAction`s"): the search box and the
  line under the selector are left to the UI tests; the "second client" of item 9 is a second
  `ApiClient` of the same account; since the tests of one binary run in parallel, every test
  checks the whole log captured so far instead of one test running last.
- **§12, parity.** As listed there, plus `screenshot_suite.rs`'s
  `community_profile_parity_names_every_screen` (each scene of `COMMUNITY_PROFILE_SCREENS` is
  named in `docs/parity/profile.md`); `profile-type` and `profile-community-nickname` keep
  owner 20 and are listed in `settings_nav.rs`'s `ADDED_BY_LATER_SUB_PROJECTS`, since their
  section of the skeleton is User settings' (7).

## 18. Amendment 2026-12-25: a still avatar without per-community profiles

The server changed (fluxerapp/fluxer PR 4799, `GuildMemberOperationsService.ts`); this replaces
what §0 finding 3, §3.5, §5.4, §5.5, §9.4 and §13 D3 say of the avatar. The banner, the bio and
the accent colour are as before.

- `feature_per_guild_profiles` no longer restricts `avatar`. An animated one needs
  `feature_animated_avatar`, else 400 `ANIMATED_AVATARS_REQUIRE_PREMIUM`. `GuildModel` shows the
  avatar of an account that lost the grant as the same hash without `a_`.
- An unverified account under the enforced interaction tier cannot set an avatar (403
  `PROFILE_EMAIL_VERIFICATION_REQUIRED`) but can clear it. `limits::community_avatar` greys "Use
  custom image" and "Change avatar" for it; "Remove avatar" and the other modes work. The legacy
  tier locks the whole form (§5.11).
- The client cannot tell an older server beforehand. After a save it compares the returned member
  with what was sent (`draft::avatar_dropped`): a dropped avatar goes back to the server's, with a
  message under it and in the toast, and nothing is sent again.
- The devserver has the rule, with `drops_avatar` for an older server
  (`community_profile_old.toml`) and `community_profile_unverified_enforced.toml`.
