//! The original's hand-written search keywords (#1280): what its settings search index gives
//! each entry besides its label and description
//! (`fork:fluxer_app/src/features/user/components/settings_utils/search_index/*Index.ts`),
//! for the rows this client draws, by the row's label here ([`for_label`]). An entry of the
//! original whose row has another label here is under this client's label (its `id` is in
//! the comment above it); keywords that name a value (`{appName}`, `{count, plural …}`) are
//! left out, and so are the entries of pages this client does not draw (Plutonium,
//! applications' editors, gift inventory's purchases, the web app's own switches).
//!
//! `crates/flaxative-ui/tests/settings_search.rs` checks that every label here is a row of the
//! index, so a renamed row cannot silently lose its keywords.

/// The keywords of a row, by its label (as the page shows it).
#[must_use]
pub fn for_label(label: &str) -> &'static [&'static str] {
    KEYWORDS
        .iter()
        .find(|(row, _)| *row == label)
        .map_or(&[], |(_, keywords)| keywords)
}

/// Every row with keywords: its label, its keywords.
#[rustfmt::skip]
pub const KEYWORDS: &[(&str, &[&str])] = &[
    // `accessibility-confirm-calls`
    ("Confirm before starting calls", &["Call confirmation", "Confirm calls", "Start call", "Video call", "Ring", "Silent call", "Shift"]),
    // `accessibility-underline-links`
    ("Always underline links", &["Underline", "Underline links", "Link underline", "Hyperlink", "Link styling"]),
    // `accessibility-dim-strikethrough-text`
    ("Dim strikethrough text", &["Strikethrough", "Strike through", "Deleted text", "Gray text", "Markdown"]),
    // `accessibility-dm-message-previews`
    ("DM message previews", &["Direct message preview", "Direct message previews", "Direct message inbox preview", "Message preview", "Message previews", "Inbox preview"]),
    // `accessibility-textarea-focus-ring`
    ("Show focus ring on chat text area", &["Focus ring", "Text area", "Text area focus ring", "Message input", "Composer focus"]),
    // `accessibility-stay-interactive-unfocused`
    ("Stay fully interactive when unfocused", &["Unfocused", "Window focus", "Animations while unfocused", "Animation playback", "Hover effects", "Tooltips", "Power saving"]),
    // `accessibility-sync-reduced-motion`
    ("Sync reduced motion setting with system", &["Sync motion", "Sync reduced motion", "System reduced motion", "System motion", "Prefers reduced motion"]),
    // `account-email`
    ("Email address", &["Email", "Mail", "Address", "Contact"]),
    // `account-password`
    ("Password", &["Credentials", "Login", "Security", "Change password"]),
    // `account-recovery-kit`
    ("Recovery kit", &["Recovery", "Lost password", "Print", "Password"]),
    // `account-2fa`
    ("Two-factor authentication", &["Two-factor", "Multi-factor", "Authentication", "Authenticator", "One-time password", "Security"]),
    // `account-backup-codes`
    ("Backup codes", &["Recovery", "Codes", "Two-factor backup"]),
    // `account-passkeys`
    ("Passkeys", &["Passkey", "Web authentication", "Passwordless", "Face recognition", "Biometric", "Biometrics", "Fingerprint", "Security key", "Hardware key", "Add passkey"]),
    // `account-disable`
    ("Disable account", &["Turn off", "Deactivate", "Suspend"]),
    // `account-delete`
    ("Delete account", &["Close account", "Deactivate"]),
    // `advanced-hide-blocked-messages`
    ("Hide messages from blocked users", &["Blocked users", "EXPERIMENTAL"]),
    // `appearance-hide-keyboard-hints`
    ("Keyboard hints", &["Hide keyboard hints", "Tooltip shortcuts", "Shortcut badges"]),
    // `appearance-voice-channel-join-behavior`
    ("Voice channel join behavior", &["Confirm before joining voice channels", "Voice channel confirmation", "Confirm voice join", "Join voice", "voice channel", "Community voice", "Two clicks"]),
    // `applications-dev`
    ("Applications", &["Bots", "Developer", "Interface", "Authorization", "Create application", "Documentation"]),
    // `authorized-apps`
    ("Authorized apps", &["Applications", "Authorized", "Authorization", "Permissions", "Third party", "Integrations"]),
    // `blocked-users`
    ("Blocked users", &["Blocked", "Block", "Users", "Unblock"]),
    // `chat-settings-auto-send-gifs`
    ("Automatically send GIFs when selected", &["Animation", "Animations", "Automatically send animation", "Automatically send animations", "Animation picker", "Animation behavior", "Send animation"]),
    // `chat-settings-save-gif-favorites`
    ("Save GIF favorites as saved media", &["Animation", "Animations", "Favorite animation", "Favorite animations", "Animation favorites", "Saved media", "Star animation", "Animation behavior", "Animation saving", "Save animation"]),
    // `chat-settings-media-buttons`
    ("Media buttons", &["Media attachment buttons", "Download button", "Favorite button", "GIF indicator"]),
    // `chat-settings-preupload-attachments`
    ("Upload attachments before sending", &["Pre-upload attachments", "Early upload", "Attachment upload", "file upload", "Media attachment buttons"]),
    // `chat-settings-strip-tracking`
    ("Strip tracking parameters from URLs", &["Tracking", "Tracking parameters", "Marketing parameters", "Referral parameters", "Clean link", "Sanitize link", "Strip tracking", "Strip parameters"]),
    // `chat-settings-trust-domains`
    ("Trust all external links", &["Trust all", "Trust all links", "Trusted domains", "Trust domain", "External link warning", "Link warnings"]),
    // `chat-settings-message-action-bar`
    ("Message action bar", &["Action bar", "Message hover", "Hover buttons", "Quick reactions", "Shift expand", "Expand action bar", "More button", "Message buttons"]),
    // `chat-settings-expression-autocomplete`
    ("Expression autocomplete", &["Colon autocomplete", "Emoji autocomplete", "Sticker autocomplete", "Saved media"]),
    // `chat-settings-input-buttons`
    ("Message input buttons", &["Composer buttons", "GIF button", "Emoji button", "Send button", "Saved media"]),
    // `chat-settings-convert-emoticons`
    ("Turn text smileys into emoji", &["Emoticons", "Emoticon", "ASCII smileys", "Smiley face", "Text replacement", "Emoji autocomplete"]),
    // `chat-settings-keep-attachments-on-empty-edit`
    ("Keep attachments when clearing an edit", &["Empty edit", "Clear message text", "Delete prompt", "Message editing", "Keep attachments"]),
    // `chat-settings-scroll-to-bottom-on-send`
    ("Scroll to bottom when sending a message", &["Scroll to bottom", "Sent messages"]),
    // `chat-settings-skip-mark-all-as-read-confirmation`
    ("Skip \"Mark all as read\" confirmation", &["Mark all as read", "Mark as read", "Inbox", "Confirmation", "Confirm", "Prompt", "Skip"]),
    // `chat-settings-double-click-message-actions`
    ("Double-click a message to edit or reply", &["Double-click", "Quick reply", "Message editing"]),
    // `chat-settings-hide-muted-channels`
    ("Hide muted channels by default", &["muted", "Muted channels", "Hide muted", "Hide muted channels", "New community muted"]),
    // `chat-settings-sequential-file-send`
    ("Send file messages in order", &["Sequential send", "File ordering", "Ordered upload", "Serial send", "file upload"]),
    // `client-developer-mode`
    ("Developer mode", &["Developer", "Debug", "Copy identifier"]),
    // `advanced-autostart`
    (flaxative_core::product_text!("Launch ", " at login"), &["Automatic start", "Launch at login", "Startup", "Desktop startup", "Run at login", "Start with computer", "Boot"]),
    // `advanced-start-minimized`
    ("Start minimized", &["Minimize", "Startup", "Launch at login", "Tray", "Hide window", "Background"]),
    // `advanced-remember-window-state`
    ("Remember window size and position", &["Window", "Window state", "Window size", "Window position", "Remember window", "Desktop window", "Size", "Position", "Bounds"]),
    // `advanced-native-title-bar`
    ("Use the system title bar", &["Title bar", "Native title bar", "Window chrome", "Window decorations", "Frame", "Custom title bar", "Desktop window"]),
    // `advanced-tray-icon`
    ("Show system tray icon", &["Tray", "Tray icon", "System tray", "Menu bar", "Status icon", "Notification area", "Desktop window"]),
    // `advanced-minimize-to-tray`
    ("Minimize to tray", &["Minimize", "Tray", "Hide window", "Background", "Desktop window"]),
    // `advanced-close-to-tray`
    ("Close to tray", &["Close", "Tray", "Background", "Keep running", "Exit", "Desktop window"]),
    // `devices-sessions`
    ("Devices", &["Sessions", "Login", "Active", "Signed in", "Current device", "Other devices", "Linked devices"]),
    // `embed-debugger`
    ("Embed debugger", &["Developer", "embed", "Unfurl", "URL"]),
    // `gift-inventory`
    ("Redeem a gift", &["Gifts", "Inventory", "Codes", "Redeem", "Gift codes", "Gift link"]),
    // `keybinds-shortcuts`
    ("Shortcuts", &["Keyboard shortcuts", "Hotkeys", "Keyboard", "Keys", "Hotkey", "Shortcut", "Bind", "Bindings", "Quick switcher", "Mark read", "Mark as read", "Mark channel as read", "Bookmark", "Bookmark message", "Pin", "Pins popout", "Inbox", "Inbox popout", "Zoom in", "Zoom out", "Reload", "Navigate"]),
    // `keybinds-custom`
    ("Custom shortcuts", &["Add a shortcut", "Reset to defaults", "Disable built-ins", "Sync shortcuts", "Shortcut conflicts"]),
    // `keybinds-defaults`
    ("Default shortcuts", &["Built-in shortcuts", "Message shortcuts", "Navigation shortcuts", "Chat shortcuts", "Voice and video shortcuts"]),
    // `keybinds-ptt`
    ("Push to talk", &["Shortcut", "Key"]),
    // `keybinds-mute`
    ("Toggle mute", &["Mute", "Shortcut"]),
    // `keybinds-deafen`
    ("Toggle deafen", &["Deafen", "Deafen shortcut"]),
    // `language-locale`
    ("Interface language", &["Language", "Locale", "Translation", "Localization"]),
    // `language-time-format`
    ("Time format", &["Time", "Twelve-hour", "Twenty-four-hour", "Morning time", "Evening time", "Clock", "Military time", "System time format", "Browser time format", "Locale time format"]),
    // `language-spellcheck`
    ("Spellcheck", &["Spelling", "Dictionary", "Dictionaries", "Personal dictionary", "Automatic language detection", "Misspelled words"]),
    // `linked-accounts-connections`
    ("Connections", &["Linked accounts", "Linked", "Accounts", "Bluesky", "Domain", "Verify", "Verification", "External", "Social"]),
    // `profile-avatar`
    ("Avatar", &["Profile picture", "Photo", "Image", "Picture"]),
    // `profile-banner`
    ("Banner", &["Cover", "Header", "Background"]),
    // `profile-username`
    ("Username", &["Name", "Display name", "User", "Handle", "Tag"]),
    // `profile-display-name`
    ("Display name", &["Global name", "Profile name", "Name"]),
    // `profile-bio`
    ("About me", &["Description", "Biography"]),
    // `profile-accent-color`
    ("Accent color", &["Accent", "Color", "Theme color", "Profile color"]),
    // `profile-pronouns`
    ("Pronouns", &["Identity", "He", "She", "They"]),
    // `profile-type`
    ("Profile type", &["Global profile", "Community profile", "Per-community profile"]),
    // `profile-community-nickname`
    ("Community nickname", &["Nickname", "Profile nickname", "Per-community profile"]),
    // `notifications-unread-badge`
    ("Enable unread message badge", &["unread", "Unread badge", "Unread message badge", "Application icon badge", "Message badge", "Dock badge", "Taskbar badge"]),
    // `notifications-afk-timeout`
    ("Push notification inactive timeout", &["Idle", "Idle timeout", "Away", "Inactive", "Inactive timeout", "Mobile push timeout", "Push timeout", "Desktop away"]),
    // `notifications-master-volume`
    ("Master volume", &["Volume", "Output volume", "Notification volume"]),
    // `voice-video-automatic-gain-control`
    ("Automatic gain control", &["Gain control", "Microphone gain", "Custom voice processing"]),
    // `voice-video-screen-share-codec`
    ("Screen share codec", &["Screen sharing codec", "Codec", "Video codec"]),
    // `voice-video-screen-share-av1-opt-in`
    ("Allow AV1 for screen sharing", &["AV1", "Codec", "Video codec"]),
    // `voice-video-screen-share-hevc-opt-in`
    ("Allow H.265 (HEVC) for screen sharing", &["HEVC", "Codec", "Video codec"]),
    // `voice-video-screen-share-preview-behavior`
    ("Screen share preview behavior", &["Screen share preview", "Picture-in-picture", "PiP", "Stream preview"]),
    // `voice-video-screen-share-encoder-controls`
    ("Screen share encoder controls", &["Encoder path", "Software encoder", "Hardware encoder", "SVC"]),
];
