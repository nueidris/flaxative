# Changelog

What changed in Flaxative, for the people who use it. The client shows these lines under
Settings → Advanced → Updates ("What's new"), and each release page lists its own.

How to write it:

- Add a line under `## Unreleased` in the same branch as the change, in the subsection that fits.
  One line per change, in plain words a user understands (what they see or can now do), no
  internal names, no CI, test, lockfile or refactoring news. It may end with one issue or PR
  number in brackets, `(#1541)`; the client turns it into a link to that issue.
- Subsections, only these three, in this order (others are read as Other):
  `### Highlights` (the big changes, shown first and when the list is folded),
  `### Fixes`, `### Other`.
- Plain text only, one line per entry (no wrapping): no Markdown links, no nested lists, no `* `
  bullets. A line is at most 300 characters.
- Never edit or reword a line that has shipped: a changed line counts as a new one.

How lines get their version (nothing to do per release):

- Release CI (`tools/release/changelog.jq` and `changelog-history.sh`, run by
  `.forgejo/workflows/release.yaml`) reads this file at the commit it builds. A line under
  `## <version>` belongs to that version. A line under `## Unreleased` belongs to the oldest
  release (tag `native-<version>`) whose CHANGELOG.md already has it, anywhere in the file, or
  else to the version being built. Tags never move, so a line keeps the version it first shipped
  in, whatever happens to the update feeds.
- The result goes into the update manifest (`latest.json`, then `nightly.json`) as `changelog`
  (the newest 60 versions with lines), and the version's own lines into its release page under
  "What's new". The client reads it from the manifest it already fetches; no other request.
- Tidying (now and then): move shipped lines from `## Unreleased` into the `## <version>`
  section of the version they first shipped in (its release page lists them). CI reads the
  CHANGELOG.md of the newest 300 earlier releases only, so a line left in `## Unreleased` for
  longer than 300 releases would be announced again as new. Tags of every branch count: a line
  belongs to the oldest release that had it, whichever branch built it.
- When CI cannot read a release's file, the lines it could not date count as new in that one
  build's manifest, and that release page gets no "What's new".
- Format rules are checked: a heading other than these, a wrapped (continued) line or a `* `
  bullet fails the build (`cargo xtask ci` runs the script on this file).

## Unreleased

### Highlights

- Polls: vote, change or take back your vote and watch the results move, see who voted where the poll allows it, create a poll from the plus menu, end your own early, and jump from the result message to its poll (#3)
- A community's icon in the community bar shows how many messages are unread there, from 1 to 99 and then 99+, in place of the small white unread mark, on servers that count them; elsewhere nothing changes
- The member list of a community of any size now scrolls from its first member to its last: members load as you scroll, with grey placeholder rows for a moment where they have not arrived yet (#195)
- The voice overlay can sit anywhere on the screen: Settings → Voice & video → Overlay has "Horizontal offset" and "Vertical offset" to move it away from its corner (#1059)
- "Change avatar" and "Change banner" in Settings → Profile offer "Choose a GIF" beside "Upload a file", as in the web app (#1097)
- In developer mode the menus have "Debug user", "Debug member", "Debug channel" and "Debug community", which show the record as JSON, as in the web app; a voice participant's menu has "Copy user ID", and the channel name in the voice panel opens the call's channel (#1243)
- A community's icon and banner can be a GIF chosen from the GIF picker: "Choose a GIF" sits beside "Upload a file" where the community may use animated pictures (#1568)
- Community settings have a Soundboard tab, as in the web app: search the community's sounds, see the free slots, upload a sound (also by dropping a file on the window), and preview, edit or delete each sound (#1573)
- Read aloud: "Speak message", /tts heard from every channel you have not muted (queued, up to 10), automatic narration, and Text-to-speech settings. English uses a natural voice downloaded once (92 MB); other languages your system voice (#1239)
- Send voice message in the plus menu, or Ctrl+Alt+V, records a voice message you can trim before sending. (#1238)
- An admin's registration link (https://<instance>/register?registration_url=…, opened with --url or from another launch) now opens the registration form on that instance, also when public registration is closed, as in the web app (#1550)
- Settings → Profile has "Badges": choose which of your badges other people see on your profile, and hide a badge's purchase date or pass count, as in the web app (#1095)
- On an instance with four-digit tags you can now change your username in Settings → Profile; the tag shows beside it, and if the name is taken with your tag you are asked before it is rerolled (#1093)
- The registration form suggests a username from your display name, and on an instance with unique usernames says whether the one you typed is available (#1351)
- On an instance that sends email, "Forgot your password?" now asks the instance to email you a reset link, as the web app does; paste the emailed link with "I have a reset link" (#1461)
- Settings → Profile has "Profile local time": choose your time zone and who may see your local time on your profile, as in the web app (#1094)
- Settings → Advanced → Updates shows what's new in an available update, and in the version you run
- Companion apps using the local status API (stream decks, overlays) are now told which game you are playing, unless game detection is off, the game is hidden, you are invisible or streaming privacy is on (#1146)
- With the Move Members permission you can drag someone in a voice channel onto another voice channel in the channel list to move them there, as in the web app (#1555)
- Flaxative no longer signs in to fluxer.forked.io by default: on a first start the instance field is empty, and nothing is sent anywhere until you type the address of your instance (accounts you already have keep theirs) (#1556)
- With several accounts, click an account's name in the community bar (or Shift+Tab to it from the message box and press Enter) to collapse its group to its DM button, which then shows the unread and mention badges of everything hidden; it stays collapsed after a restart (#1576)
- Settings → Profile can now edit your profile for one community: pick it under "Profile type" to give yourself a nickname, avatar, banner, bio, pronouns and accent color there (#1092)
- Flaxative asks before it sends a message, edit, forum post or forward that looks like it has a Fluxer login, bot or app token in it; Cancel leaves your text as it was, and your personal notes are not checked
- Favorites in the inbox can search everything you saved, not only the items already loaded: type a word and press Enter or "Search all" (on instances that offer this search) (#9)
- Bookmarking a message now saves it to Favorites, on instances that have it; the "Messages" list there shows each bookmark's saved message, jumps to the original, and follows bookmarks you add or remove elsewhere (#9)

### Fixes

- The voice overlay now also hides while another app's window is in front of a detected game when "When" is "Whenever I am in a call", as in the other modes; with no game detected it still shows in every call (#1553)
- On Windows and X11 desktops, while a game is detected, the voice overlay hides when another app's window is in front, instead of showing over every window; Wayland desktops are not covered yet (#1553)
- The voice overlay is sharp on a Wayland desktop scaled to 125 % or 150 %: it is drawn at that scale instead of the next whole one and shrunk (#1061)
- Previews of text and code files have a copy button, and their "More options" menu offers Download and Wrap text; a CSV file's preview shows its rows as a table (#377)
- A GIF from Tenor or another GIF site opens in the media viewer when clicked, playing there; and a video player keeps the keyboard shortcuts from a click on it until you click elsewhere, instead of only while the pointer is over it (#475)
- Pictures in link previews and embeds, and each picture of an embed gallery, open in the media viewer when clicked, where you can step through the gallery, zoom, save or forward them (#319)
- More cameras work: cameras that only offer RGB, grey, raw Bayer, 10-bit (P010) or the less common YUV formats (YVYU, VYUY, NV21, YV12) are no longer reported as having no usable mode (#999)
- In a call's focus layout, cameras scrolled out of the members row (fullscreen) or below the window are no longer received, and a fullscreen members row wider than the window now scrolls, as in the web app (#998)
- Voice messages from a quiet microphone are no longer quiet: the recording now uses the automatic gain control and noise suppression of Voice & Video, like a call (#1570)
- On a high-resolution display (or with the app zoomed in), avatars, community icons, banners and splashes are now downloaded at the screen's resolution, as in the web app, so they are sharp instead of blurry (#213)
- In a voice channel's call view, a participant without a camera is shown on their avatar's colour, dimmed, as in the web app, instead of the same grey for everyone (#212)
- A profile banner is cropped to its 17:6 shape before it is used, and animated avatars and banners can be cropped too, every frame, as in the web app (#1096)
- In the Light theme the image source picker's icons and hovered card border, and a voice message's played bars, use the stronger brand colour the web app uses there, so they read on the light surfaces (#1209)
- Profiles open faster: resting on a member, a message author or a voice participant loads their profile ahead, as in the web app; a bio now shows its lists and reveals a spoiler when you click it (#218)
- The full profile has the friend button (add, remove, accept, cancel or unblock) and a "More" menu with View global / community profile, calls, Copy username, Copy user ID, Remove friend and Block, as in the web app (#629)
- With Manage Roles, a member's profile has the "Add role" button beside Roles and an X on each role you may manage, so you add and remove roles from the profile as in the web app (#217)
- Settings → Profile: the preview card shows the badges your Badges switches leave visible instead of the saved ones, and the development server answers the badge preview (#1569)
- Search: the magnifying glass shows and changes the search scope, "Clear" empties recent searches, and "…" between result pages lets you type a page; inbox entries show their community icon, mentions can be removed, and both lists load more as you scroll (#395)
- Emoji show as pictures in messages written in Hebrew, Arabic and other right-to-left scripts, in the right reading order, and in profile bios (#295)
- In the sticker picker, the arrow keys and Enter pick a sticker, and a click on a section's title folds it (kept across your devices), as in the emoji picker (#414)
- The new thread pane's message box has a plus button to add files to the thread's first message; they show above the text, can be removed or dragged into order, and are sent once the thread is created (#392)
- In the direct messages list, a conversation's status dot turns into the typing bubble while the other person (or someone in the group) is typing, as in the web app (#383)
- Invite cards show the community's splash across the top, the invite window shows the community's splash (or the web app's pattern) behind it, and right-clicking an invite card offers Copy community ID and Copy channel ID (#632)
- The buttons and the switch of the "Your banner" card can be reached with Tab and pressed with Enter or Space (#1567)
- The community bar shows the green voice badge with a speaker when people are in a community's voice channels (the camera or screen share icon when one is on), and on a direct message whose call has someone in it, as in the web app (#1579)
- Muting a category or server right after unmuting a channel in it (or any two quick mute changes in one server) no longer sometimes loses the second change, which let muted messages notify and be read aloud (#1578)
- Mentions of people in messages now draw the emoji in their names as pictures instead of empty boxes, and still open their profile and menu (#1566)
- Windows: videos in VP8, VP9, AV1 or HEVC now play in the app, which could only play H.264 ones, and video playback can use the graphics card (#1577)
- The "Upload sound" button in community settings has its label centred, instead of sitting at the top of the button
- Animated custom emoji now play in the emoji choice of the soundboard's upload and edit dialogs, as in the soundboard itself (#1575)
- The soundboard's sound trimmer can be used in a narrow window: its dialog now opens over the whole window instead of being squeezed into the call, a handle keeps following the pointer past the waveform's edge, and a handle chosen with Tab moves with the arrow keys (#1574)
- Quitting while in a voice call now leaves the call properly first, which avoids a crash on the way out
- Quitting while a voice channel is still connecting, or while leaving a call takes too long, no longer risks a crash on the way out (#1572)
- A tall or wide picture in chat is shown whole, scaled down to fit, instead of zoomed in with its edges cut off, and the viewer opened by clicking it shows the whole picture as large as fits the window (#1563)
- The members page's "Custom date range" now picks its dates with a calendar and a time field, as in the web app, instead of dates typed as text (#1548)
- Settings → Profile is disabled, with the reason, for an account that has to confirm its email, add an email or set a password first, or whose messaging is paused, as in the web app, instead of failing when saved; an unclaimed account also sees the "Unclaimed account" notice (#1099)
- In Community settings → Overview, "Upload icon" and "Upload banner" open the web app's "Change icon" / "Change banner" picker, and an animated picture asks before it is used uncropped instead of being sent at once (#748)
- A community banner picked in Community settings → Overview now opens "Crop banner" first, to choose its 16:9 part (or a lower one with "Height"), as in the web app, instead of being sent as picked (#747)
- Linux: starting Flaxative while it is closing to install an update now waits for the install and opens the updated version, instead of the old one downloading the same update again; and a second Ctrl-C during that wait is no longer lost (#1558)
- When the server refuses the password or code you gave to "Verify it's you" for another reason than a wrong answer (for example its length), the dialog now asks again, as in the web app, instead of failing the action (#724)
- Uploading or replacing your own name banner now shows how much of the picture has been sent, such as "1.2MB of 3.4MB" (#1546)
- Settings → Profile shows a refused field's message under that field (display name, pronouns, about me, avatar, banner, …) instead of only in the save bar, as the web app does (#1560)
- Channel and role mentions in messages now draw the emoji in their names as pictures instead of empty boxes (#655)
- With a thread open beside the channel, the channel header keeps showing the channel's name: the topic is hidden and the search bar shrinks, down to a search button in a narrow window, as in the web app (#656)
- "Create a community" now lets you crop the picked icon (zoom, move, rotate) before it is used, as in the web app (#604)
- In a voice channel, after the server's AFK timeout without input or speaking, you are moved to the server's AFK channel, as in the web app (#1554)
- A message deleted just after you sent it (for example by clearing your personal notes) no longer reappears a moment later (#1559)
- "Stereo microphone" now sends your microphone in stereo to the others in the call (in a channel of 64 kbps or more), instead of mixing it down to mono; below that it is sent in mono again (#1562)
- A voice channel's quality (its bitrate in Channel settings) is now used for your microphone: when you join, and at once for everyone in the call when it is changed, instead of always 64 kbps (#1561)
- "Add note" in a user's menu now opens their profile with the note ready to type in, as in the web app (#629)
- A copied recovery key or backup codes are cleared from the clipboard after 60 seconds, if nothing else was copied since (#1469)
- The settings search also finds a setting by the other words the web app knows it by, such as "tooltip shortcuts" for Keyboard hints (#1280)
- Toasts after friend requests, leaving a community, sending an invite, closing or leaving a DM, publishing an announcement and deleting a thread now show instead of nothing (#1552)
- Confirmations and errors from the settings, such as "Password changed", a recovery kit that could not be made or "Roles updated", now show as a toast instead of nothing (#1551)
- Changing the quality of a screen share while it runs (its bitrate, or what it keeps when the network is short) now takes effect at once instead of at the next share (#224)
- A stereo screen share's sound now also arrives in stereo from a voice server that does not use a single connection per call (#359)
- On Linux, sharing the window of a Flatpak app with its sound now captures that app's sound instead of none (#1270)
- On Linux, when a screen share's sound is lost while you share (the sound server restarted), an application share switches to the whole system's sound and any other share ends and tells you, instead of going on silently; starting a share's sound is also quicker on a busy desktop (#225)
- A member's name style font no longer draws characters of messages or other text that your own fonts lack; it is used for that member's name only (#1484)
- Pictures are now only downloaded from your instances' media servers, as name banners and fonts already were, so a message or profile can no longer make Flaxative fetch a picture from anywhere else (#1497)
- On Linux with X11 or the desktop's global shortcuts, a push-to-talk or other shortcut held when the screen locks or the computer goes to sleep is now let go instead of staying held until the next key release (#940)
- The in-game overlay now reacts at once when the screen locks, the display's scale or layout changes or its window is lost, instead of waiting until someone in the call speaks or joins (#1062)
- Text and code files sent in a message now show their first lines inline, coloured by language, with a button to expand them up to 100 lines, as in the web app (#377)
- Invite cards and the invite window now show the community's icon and, for a group invite, the inviter's avatar instead of initials and a default avatar (#632)
- A community's banner now keeps its own shape, is never taller than 30% of the window, and slides away as you scroll the channel list, the header turning solid behind the name; communities with a detached banner show it at the top of the channel list (#208)
- Role icons now show next to members' names in messages and before the role's name in the member list, as in the web app (#210)
- The first code block of a language (TypeScript most of all) no longer freezes the window for a moment: it shows as plain text for an instant while it is coloured in the background (#539)
- The menu of a pinned message, search result or inbox entry whose channel has not loaded it no longer offers Reply, Edit, reactions, Mark as unread or Create thread, which did nothing there (#863)
- Spoilers in embeds now reveal when clicked, each on its own instead of together with the message's, and the preview of a link sent as a spoiler stays covered until you click it (#381)
- Bot embeds now show bold, links and custom emoji in their titles and field names, and Markdown in every field value, as in the web app (#666)
- A community you never opened lands on its first text or voice channel rather than a forum, forum post previews end with "…" when cut, and a message stays highlighted while its menu is open (#666)
- Animated GIFs (GIFV links) in a thread open in the side panel now play instead of showing a still picture (#475)
- The pinned messages and inbox popouts can be resized by dragging their bottom and left edges, and keep their size after a restart; the arrow keys and Enter choose a search suggestion (#395)
- The expression picker keeps the size you drag it to after a restart, the GIF, media, sticker and emoji buttons switch its tab while it is open instead of closing it, the arrow keys and Enter pick an emoji, and a click on a section's title folds it (#414)
- The new thread pane has a message box: what you type there is sent as the thread's first message once the thread is created (#392)
- Stickers, saved media and GIFs sent from the pickers now show at once as a message being sent, and a send that fails shows as failed with Retry instead of vanishing (#374)
- The pause button of an audio file now pauses it, and play resumes it where it was, instead of stopping it and starting over (#576)
- Game activity notices a game within 5 seconds of starting it and within 10 seconds of quitting it, instead of 15 to 30 seconds (#1549)
- After creating an account on an instance where you sign in with a username, your recovery kit is shown right away, as in the web app (#1352)
- When an instance refuses a date of birth as too young, creating an account is blocked on this computer for a day, as in the web app (#1352)
- Creating an account on a hosted instance that names no terms of service or privacy policy now links its website's, as in the web app (#1352)
- Calls: every tile of someone else in the grid has its "⋯" menu button, a DM call's control bar has "More options", the camera menu's devices show the camera icon and "Camera preview" shows a spinner while the camera starts (#998)
- Emoji in channel and community names now show as pictures in the message box's placeholder, the community rail's tooltips, the voice panel, the call and picture-in-picture headers, and the forward, invite and notification settings dialogs (#655)
- The keys you press, what you type outside a text field and your push-to-talk key no longer show up in the debug log (#919)
- With several accounts, a picture, entrance sound or soundboard sound being picked or trimmed when another account comes to the front no longer ends up in that account's settings or communities: the half-done dialogs of the account that left are closed (#1379)
- The message box and other text fields keep their focus and cursor while a menu, popout or dialog opens or closes over them, and animated emoji play in a message menu's "Add reaction" list (#552)
- Community settings: the members page's "…" lets you type a page number and the table scrolls sideways in a narrow window, voice regions show their flags and can be searched by id, the unsaved-changes bar fades in, and a role's permission override can copy its ID (#777)
- Create channel has the "Private channel" switch again: it asks which members and roles may see the new channel, as in the web app (#776)
- When the server refuses a community's Overview changes, its reasons now show under the name, icon or banner they concern instead of in the save bar (#749)
- When the connection to the server is lost long enough to start a new session (a server update, a longer network drop), you now stay in your voice channel instead of seeing "Connection failed" (#1410)
- On an older instance, marking a community as read sends one request instead of one per channel (#623)
- The voice card on someone's profile now opens the voice channel they are in, not only its community (#656)
- Opening a very long sound file (an hour-long recording, say) in the trimmer for the soundboard or an entrance sound no longer uses gigabytes of memory: only its first 10 minutes are shown and can be trimmed, and the trimmer says so (#410)
- A surround (5.1 or more) sound file trimmed to mono for an entrance sound or the soundboard now mixes all its channels instead of the first two, and its waveform in the trimmer shows all of them (#410)
- On an instance that runs as a single community, the community everyone joins no longer offers "Delete community" in its settings, as in the web app (#725)
- Links to your instance's marketing site and gift links now open without the external link warning, as other links of the instance do (#578)
- Channels and communities you never set a notification level for now follow the community's default (or mentions only in large communities) instead of notifying for every message, and the quick switcher's Unread section follows it too (#558)
- With an NVIDIA graphics card, H.264 and H.265 screen shares you watch no longer show each picture one frame late, and an H.265 share that changes size is shown at its new size instead of stretched (#366)
- Shift+Insert pastes, Ctrl+Insert copies and Shift+Delete cuts in every text box
- When someone changes their avatar, the member list and their earlier messages show the new one right away instead of after a restart (#1103)
- A virtual microphone, such as a soundboard's, chosen as the input device in the voice settings is now used instead of the default microphone (#344)
- On Wayland, opening Flaxative again or clicking one of its notifications now brings its window to the front instead of leaving it behind other windows, and a click on the tray icon brings back a minimised window (#941)
- Quitting while a video is open, a screen share runs or the voice diagnostics are being gathered no longer risks a crash on the way out (#1389)
- Your own name no longer goes missing from a voice channel's list of users when the server reports an earlier connection of yours there after you joined (#1543)
- While you share your screen, your own stream tile now says "What you're sharing isn't updating" when the shared screen or window stops sending new pictures (#246)
- Moving the progress bar of an audio file before playing it now makes it start from there (#577)
- The playback speed you choose for an audio file now applies to every audio file, and the one for a voice message to every voice message, and both are remembered after a restart (#575)
- The right-click menu of someone in a voice channel now also has View profile, Start voice call, Add note, Change friend nickname, the friend request rows and Block or Unblock, as the menu of a member has (#636)
- A voice channel's user limit badge now also steps aside while the channel's menu or chat is open, and a join refused because the channel is full no longer leaves "Connection failed" under the "Voice channel full" message (#634)
- The DM list's Friends entry now shows how many friend requests wait for you and stays highlighted while the friends page covers a DM, muted DMs look muted, and changing a friend's nickname waits for the server and then says "Nickname updated" (#633)
- Changing the camera quality while your camera is on now also changes how much it sends, instead of keeping the old quality's bitrate until the camera is turned off and on (#997)
- Create a community now shows the note about your instance's community guidelines with a link to them, and the invite window's Copied goes back to Copy after 3 seconds (#604)
- Clicking the tray icon brings a window that's behind other windows to the front instead of hiding it; it still hides the window when it's already in front (#1545)
- The message box of your personal notes now reads "Message Personal notes" instead of "Message #" (#451)
- A message box hint too long for the box, such as a thread's in the side panel, now stays on one line and ends with "…" instead of being cut off halfway (#419)
- Messages from blocked users that you reveal now sit on the same shaded background as their "blocked messages" row (#601)
- "Mark as read" on the new messages bar now also scrolls the chat down to the newest messages when you had scrolled up (#418)
- On Linux, when your desktop's autostart settings turn Flaxative off, it no longer turns itself back on at the next start; Settings → Desktop says it was turned off there (#926)
- The Flaxative Preview names itself "Flaxative Preview" in its tray icon and menu, its system-wide shortcut instructions and, on Windows, in Task Manager, so it no longer looks like the daily Flaxative (#1319)
- Changing the volume of videos and audio attachments step by step, with the keyboard or the slider, no longer writes your settings file at every step (#427)
- On Linux, the "Audio sources" menu of a screen share no longer gets stuck waiting when the list of audio sources never comes; opening the menu again or "Refresh audio sources" asks again (#357)
- Relative times such as "in 2 hours" in profile bios, forum post guidelines and the forum post preview now count from the current time instead of showing decades (#1003)
- Without a custom status, the user area under your name now shows your status, such as "Online" or "Idle", as the original app does (#599)
- A custom status with a community emoji now shows the emoji in the direct messages list instead of an empty box (#600)
- A custom status whose emoji was sent as a name such as :smile: now shows the emoji instead of the name (#546)
- While streaming privacy hides personal information, Settings → Accounts no longer shows your accounts' usernames and servers: it is hidden like My Account, Devices and Authorized apps (#1393)
- Copying a picture's link in the image viewer and copying the channel link with Ctrl+Shift+L now confirm it with a message, shown above the image viewer when it is open (#638)
- With "Encoder path" set to "Prefer software", screen shares no longer pick H.264 first, which drops many frames on busy screens in software; VP9 is preferred instead (#231)
- Removing a message from Recent mentions in the inbox now works instead of failing (#362)
- In a channel with slowmode, the countdown also starts from the wait the server reports while you type, not only after you send (#307)
- Videos playing in chat now pause while the Flaxative window is minimised or hidden, and carry on when it is back (#420)
- "Disable" under "Screen share previews are enabled." in the screen share picker now turns your stream previews off (#238)
- An @everyone in a muted direct message now counts as a mention, as in the web app (#650)
- While Flaxative's window is minimised or in the tray, watching a stream or showing a camera no longer keeps the screen from dimming and sleeping; your own screen share still does (#916)
- With several accounts, sharing your screen, watching a stream or showing a camera in a call keeps the screen awake even when another account is in front (#1397)
- A member banner or name font whose server redirects it to another host is no longer asked for again every minute (#1510)
- When more than five people leave or join a call at once, the in-game overlay no longer shows "joined" and "left" notes for them, also when it was idle (#1083)
- On X11 at a display scale other than 100 %, a window saved on a monitor that is no longer there now opens on a screen instead of off every screen (#1253)
- With text smileys turned into emoji, a smiley inside a Markdown link such as [see :) here](https://example.org) is now left as typed, as in the original app (#347)
- Typing a name after @ now lists the best matching members first instead of the people who spoke last; they still come first for a bare @ (#347)
- On a computer without a usable graphics card, avatars are now round instead of square (#1065)
- A link preview with several pictures now lays them out like pictures attached to a message instead of as a grid of small squares (#319)
- Clicking a voice channel you are in only on another device now joins it from this device instead of just opening it, and your own row in the channel is highlighted as in the original app (#111)
- A collapsed category with several voice channels now lists everyone in them in name order instead of channel by channel (#111)
- Text typed in the message box while you edit a message is no longer lost when you switch channels or finish the edit, and a key pressed while no box has focus now goes into the message being edited (#400)
- Escape now closes the "Select friends" window and the group settings, as in the original app (#383)
- A long display name in a profile card is now drawn a little smaller so more of it fits, as in the original app (#218)
- If you can manage roles, a member's profile card now shows its Roles section even when they have none, saying "This user has no roles in this community." (#217)
- Signing in again as a user whose account you already have open, which only brings that account to the front, now ends the session that sign-in made on the server instead of leaving an extra one among your devices (#1366)
- A link to an instance kept for an account you were adding no longer waits forever when that sign-in only brings an account you already have to the front: it opens there when that account is on the link's instance, and is dropped otherwise (#1381)
- With several accounts, a click in the account in front right after a click in another account's part of the server list now lands in the account you clicked last (#1387)
- With several accounts, Accessibility → Saturation now shows and changes the saturation the window is drawn with (the first account's), instead of the account in front's, which the window does not use (#1391)
- A status change made just after the computer's clock jumped forward (a time correction, waking from sleep) is no longer at risk of being silently dropped by the server (#1517)
- The X on a pin in the pinned messages list now asks "Send this pin back in time?" with an "Unpin it" button, and holding Shift while clicking it unpins at once (#477)
- Changing a search, its sort, page or scope while results are still loading no longer shows the earlier search's results (#353)
- In the status menu, a status's "for how long" list now opens once the pointer has rested on it for a moment instead of as soon as the pointer passes over it (#598)
- A community channel without a name is now shown by its type, such as "Text", "Voice" or "Forum", in the channel list, search results and channel mentions, instead of a blank name or "unknown-channel" (#479)
- Cancelling an upload just as it finishes no longer leaves the files that were already sent in the composer, where they could be sent a second time (#336)
- Files dropped with Shift held now wait for slowmode and ask before notifying @everyone, like a normal send, and long pasted text turned into a file no longer comes back as text in the composer after a quick restart (#355)
- In the thread side panel, the message box of a thread now reads "Message #name" like a channel's, and says "You can't send messages in this channel." while you can't write there, as does a new forum post's text box (#602)
- A recording made with --record no longer contains the audio file of a soundboard sound you upload (#398)
- Limits your plan raises (message length, upload size, reactions, group DM size, communities, stream quality, entrance sounds and more) now apply everywhere in the client, not only in the profile settings (#1100)
- Settings written by a newer version of Flaxative are no longer lost when an older version saves the settings file (#882)
- On Windows, opening Flaxative again or opening a fluxer:// link hands it only to your own running Flaxative, never to a program another user of the computer started (#896)
- Started where there is no display, Flaxative now says so and exits instead of crashing (#98)
- Turning the mouse wheel over the messages of a channel now scrolls them smoothly, as in the original app, instead of in jumps; with reduced motion on they still move at once
- A video whose sound ends before its pictures no longer freezes when the sound ends, and no longer loads the rest of the video into memory while it plays (#469)
- Muting or changing the notifications of a community or channel twice in quick succession no longer briefly undoes the second change when the server confirms the first (#559)
- Stopped with SIGTERM (kill, systemctl --user stop) while it is shutting down, Flaxative now exits with code 143 as other programs do, not 130, which means Ctrl-C (#754)
- Messages you bookmarked in an earlier session now show as bookmarked in a message's menu and in the longer bar you get with Shift, without opening the inbox first. If a bookmark cannot be added or removed, Flaxative says so and shows the previous state again

### Other

- Flaxative is free software under the GNU Affero General Public License, version 3 or later, the same licence as Fluxer.
- In a call, recording a voice message mutes you and shows "Muted while recording"; your mute comes back afterwards. (#1238)
- Voice messages show their waveform in the player. (#635)
- The FFmpeg libraries Flaxative ships for video playback are rebuilt (revision 2): they now include libavdevice, with no device in it, and carry no paths of the build machine (#445)
- Video playback now builds on the unmodified rsmpeg library instead of a patched copy (#458)
- The automatic checks of Flaxative's screens now run on Windows too, as on Linux, so Windows-only differences are caught before a release (#93)
- The camera test in Settings → Voice & video now opens the same Camera preview window as the camera button of a call (#991)
- Flaxative now names itself "Flaxative" to the server when it connects, instead of its former name "Fluxer Native" (#425)
- Ctrl+U shows or hides the member list while you type in the message box too, as in the original app, instead of underlining (#642)
- Ctrl+I opens and closes the inbox from an empty message box, as in the original app (#641)
- The window can no longer be made smaller than 800×600, as in the original app (#939)
- On Linux, the launcher menu of Flaxative now has "New direct message" beside "Open settings", which opens the friend picker to start a conversation (#942)
- In the settings search, the Up and Down arrow keys choose a result and Enter opens it (#1279)
- Settings → Advanced → Media has "Hide my stream preview thumbnail", which stops uploading preview pictures of your screen shares (#240)
- Soundboard sounds kept ready for replay now take at most about 64 MB of memory, and previewing a sound before uploading it no longer pushes them out (#119)
- Resting the pointer on a server's icon or on a thread under a channel now loads its messages ahead, as channel rows already did, so they open at once (#1323)
- Starting a thread in a text channel now offers the "Private thread" switch, so you can start a private thread that only the people you invite and moderators can see (#478)
- The voice connection details show the server's endpoint for the whole call, not only while joining (#122)
- The voice connection details show how long you have been in the call, kept through a reconnection (#109)
- Call messages say how long a call lasted, tell you when you missed one, and offer "Join the call" while it goes on (#375)
- Voice keys work while you type, as in the web app: a bare push-to-talk or mute key works from the message box (the letter is still typed), and Escape there declines a ringing call (#907)
- Companion apps get a picture for people with the default avatar, and Settings warns when another program holds the companion apps' port (#889)
- Starting Flaxative with --time-startup prints how long the start took, to the settings and to the first picture of the window; with --debug-info it then quits (#96)
- "Edit community profile" in a community's menu now leads to your profile for that community in Settings → Profile (#1092)
- Members in a community's member list sit a little further apart, as in the web app, and show at most one line under their name: with both a status and a game, the status stays and a small controller at the end of the row names the game when you point at it (#195)
- Replies start with the mention off for people who prefer none, and ask before you go against someone's mention preference. Settings → Notifications offers both preferences without that question, on servers that support it, and says when a choice could not be saved
- A still avatar for one community no longer needs premium, on servers that allow it: pick the community under "Profile type" in Settings → Profile. If the server keeps your old avatar, Flaxative says so
- The bar over a message sets your quick reactions apart with a line and no longer holds "Create thread", which stays in the menu and in the longer bar you get with Shift. That bar now has a bookmark button. In a closed or locked thread, Edit says why it is not available

## 2026.1202.589

### Highlights

- Community banners: switch a personal banner on or off per community, and keep one for all communities with "Use in all communities" (#1541)

## 2026.1202.587

### Other

- The tray icon is coloured by default, with a redrawn monochrome version (#1538)
- One Activity card per game in the member list (#1536)

## 2026.1202.585

### Highlights

- Sign in through your browser (#1534)

### Fixes

- Moving between voice channels no longer drops the connection (#1540)
- Joining voice while you are already in voice on another device asks first (#1539)

## 2026.1202.580

### Highlights

- Import a Discord server template when creating a community (#1533)
- Screen sharing uses AV1 by default when your graphics card can encode it (#1535)

### Fixes

- People who reconnect no longer show as offline in the member list (#1537)
- Personal name banners: several follow-up fixes (#1522)

## 2026.1202.574

### Highlights

- Community tags (#1530)

## 2026.1201.572

### Fixes

- Mixed right-to-left and left-to-right text no longer breaks message rendering (#1363)
- SVG images from a server are checked for safety before they are drawn (#1531)

### Other

- The licence notices of bundled images and sounds ship with the app (#1529)

## 2026.1130.570

### Fixes

- Your own banner and flag choices refresh when your member profile changes (#1528)

## 2026.1130.568

### Fixes

- Picking a banner takes off a flag you were wearing (#1528)

## 2026.1130.566

### Highlights

- Flag banners (#1528)

## 2026.1130.564

### Other

- Voice channel rows show the icon of the game a member plays (#1523)

## 2026.1129.562

### Other

- A more compact Activity card (#1523)

## 2026.1129.560

### Other

- Better spacing in the Activity card (#1523)

## 2026.1129.558

### Other

- Sounds when a stream starts and stops (#1527)

## 2026.1129.556

### Other

- The Activity section sits above the member list (#1523)

## 2026.1129.554

### Fixes

- Cached images refresh when they change on the server (#1526)

## 2026.1129.552

### Other

- Animated emoji icons in the soundboard play (#1525)

## 2026.1129.550

### Fixes

- Your own game cover is found again (#1523)

## 2026.1128.548

### Highlights

- Game covers in activities (#1523)
- Personal name banners (#1516)

### Other

- Animated banners up to 5 MiB

## 2026.1128.544

### Fixes

- Presence updates are paced so the server does not refuse them; going offline always reaches it (#1154)

## 2026.1128.542

### Highlights

- Animated GIF stickers (#1513)

### Other

- The add-reaction button on messages (#1514)
- Emoji and sticker pickers keep their scroll position (#1515)
- Game icons on Steam activities (#1502)

## 2026.1128.538

### Highlights

- Flaxative draws its own title bar, with rounded window corners (#1500)

## 2026.1128.536

### Other

- Banners are dimmed across the whole member row
- The mic test shows where the voice activity threshold is

## 2026.1127.534

### Other

- New launcher icons (#1501)
- The picker's preview plays without hovering it

## 2026.1127.532

### Fixes

- Voice and stream subscriptions reach the server in the right order (#573)

## 2026.1127.530

### Fixes

- Every name font the server offers is loaded

## 2026.1127.527

### Other

- Up to 48 name fonts

## 2026.1127.525

### Other

- Banner boxes have rounded corners
- Click a stream you watch to show it large

### Fixes

- The rate-limit message for cosmetics says how long to wait

## 2026.1127.522

### Highlights

- Member cosmetics: name fonts, colours and banners (#1499)

## 2026.1126.516

### Fixes

- Presence changes are applied in one go, so the member list no longer flickers (#1491)

## 2026.1126.513

### Other

- "Forgot your password?" on the login screen (#1468)

## 2026.1126.511

### Highlights

- Several instances and accounts in one client (#1459)

## 2026.1126.504

### Other

- Game activity has its own block in the member list (#1415)

## 2026.1125.499

### Fixes

- The soundboard shows only on instances that have it (#1409)

## 2026.1125.497

### Fixes

- The client follows server redirects only to the same server (#1405)

## 2026.1125.489

### Fixes

- No more crash when quitting while voice is starting up (#1390)

## 2026.1125.483

### Highlights

- Create an account from the login screen (#1356)

## 2026.1125.481

### Fixes

- The mic test is no longer sent to the voice channel (#1357)

## 2026.1125.478

### Highlights

- Search in the settings (#1282)

### Fixes

- Other people's voices no longer go silent after you leave a room (#1327)

### Other

- A new start-up screen and community header (#1328)
- Message previews in the direct messages list (#1281)
- Better text fields (#1277)
