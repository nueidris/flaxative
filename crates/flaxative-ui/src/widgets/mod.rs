//! Widgets shared by the screens, sized and styled after the web app's components.
//!
//! - [`avatar`]: round user avatar with an optional presence dot.
//! - [`badge`]: the mention badge (`features/ui/components/MentionBadge.module.css`).
//! - [`composer`]: the text box under the message list, with the typing line.
//! - [`day_separator`]: the dated line between the messages of two days.
//! - [`emoji`]: emoji as images (Twemoji SVG, custom emoji WebP) and the parser's emoji
//!   context.
//! - [`emoji_text`]: one line of text with emoji images, cut with an ellipsis (names).
//! - [`flag_banner`]: a member's flag behind their member-list row, drawn from art the client
//!   has and waving live on the GPU while hovered (flag banners, #1528).
//! - [`inline_flow`]: a paragraph of text runs and fixed boxes (emoji inside text).
//! - [`key_press`]: a pressable area the keyboard reaches (Tab, Enter, Space), with the
//!   focus ring while focused (the rail's group label, #1576).
//! - [`keybind_recorder`]: the shortcut recorder of Settings → Keybinds: it takes every key
//!   and mouse button of the window and ends with the combo pressed or a cancel.
//! - [`keyed_hover`]: a hover target whose exit names what it was entered as, so that its
//!   hover follows a list's row when the list changes under the pointer (the member list).
//! - [`live_badge`]: the red "LIVE" pill of somebody who shares their screen.
//! - [`message_content`]: what a message shows besides its text: attachments and stickers
//!   (Text chat 22), embeds (Text chat 23).
//! - [`message_list`]: the virtualised list of a channel's messages.
//! - [`message_content`]: the parts of a message besides its text: reply preview, forward,
//!   system message, reactions row.
//! - [`message_row`]: one message: avatar, author, time, content.
//! - [`nameplate`]: a member's banner behind their member-list row, faded and under a scrim
//!   (member cosmetics).
//! - [`button`]: the web app's `Button` (`features/ui/button/Button.module.css`).
//! - [`color_field`]: the role editor's colour field and its picker (`ColorPickerField`).
//! - [`game_icon`]: a game's square icon, or a controller glyph tile of the same size (the
//!   member list's Activity cards and the profile card).
//! - [`glass`]: what is behind a popup, blurred, where a CSS theme asks for it.
//! - [`form`]: the rows of a settings form (section, labelled value, switch, radios,
//!   dropdown, searchable select), shared by the user and the community settings.
//! - [`context_menu`]: the right-click menu (`features/ui/action_menu/ContextMenu.module.css`).
//! - [`panel`]: a large area of the client that a CSS theme can restyle.
//! - [`qr`]: a QR code drawn as quads, never an image (the two-factor set-up).
//! - [`modal`]: a card over a dimmed backdrop, closed by the backdrop and Escape
//!   (`features/app/components/dialogs/Modal.module.css`).
//! - [`settings_shell`]: the settings dialog without its content: the sizes of the original's
//!   card, its opaque sidebar and page, and the page's centred column
//!   (`features/app/components/dialogs/shared/SettingsModalLayout.module.css`).
//! - [`sideways`]: a mouse wheel that scrolls a row (the community rail across the screen).
//! - [`skeleton`]: the static placeholder of a member row the client does not hold yet (a
//!   circle and two bars of seeded widths; member list ranges, #195).
//! - [`slider`]: the mini percent slider with its 100 % detent (`features/ui/components/Slider.tsx`),
//!   and the slider over stops of the channel settings.
//! - [`stateful`]: a widget with a state of its own, under the form widgets.
//! - [`text_selection`]: selecting and copying message text with the mouse, within one
//!   message (#946).
//! - [`text_input`]: the web app's form `Input` with its label and inline error
//!   (`features/ui/components/form/FormInput.module.css`), and its multi-line `Textarea`.
//! - [`rich_text`]: message content drawn from the Markdown AST (Foundation spec §5.2).
//! - [`reorder`]: drag a row of a vertical list to another place in it (the channel list,
//!   the roles list; Server administration spec §8).
//! - [`resizable_split`]: two panes with a draggable boundary (the channel sidebar's edge).
//! - [`tooltip`]: the web app's tooltip card (`features/ui/tooltip/Tooltip.module.css`).
//! - [`tri_state`]: a permission's Deny / Neutral / Allow buttons (`PermissionStateButtons`).
//! - [`speaking_ring`]: the green ring around the avatar of somebody who is speaking.
//! - [`user_tag`]: the "BOT" badge after a name, in messages and in the member list.
//! - [`video`]: the latest frame of a `FrameBus` key, drawn by a wgpu shader (screen share).
//! - [`video_player`]: the video player of attachments, embeds, the lightbox and
//!   fullscreen, and GIFVs (Text chat 67).
//! - [`voice_state_icons`]: camera, muted, deafened and live, at the end of a voice
//!   participant's row.
//! - [`wallpaper`]: the pictures a CSS theme puts behind the client.
//! - [`width_switch`]: one of two layouts by the width it is given (a container query).
//! - [`window_corners`]: the window's rounded outer corners under the client's title bar,
//!   cut by a mask drawn last (#1500).

pub mod asset_source;
pub mod avatar;
pub mod badge;
pub mod button;
pub mod color_field;
pub mod composer;
pub mod context_menu;
pub mod covered;
pub mod date_time_picker;
// The expression picker's arrow keys (#414).
pub mod day_separator;
pub mod emoji;
pub mod emoji_text;
pub mod flag_banner;
pub mod floating;
pub mod key_intercept;
// Settings plan Task 19: the composer's focus ring.
pub mod focus_ring;
pub mod form;
// Game icons (client plan Task 6): the member row's and the profile card's game icon tile.
pub mod game_icon;
pub mod glass;
pub mod group_avatar;
pub mod inline_flow;
pub mod key_press;
pub mod keybind_recorder;
pub mod keyed_hover;
pub mod live_badge;
pub mod message_content;
pub mod message_list;
pub mod message_row;
pub mod modal;
pub mod nameplate;
pub mod panel;
pub mod popout;
// The two-factor set-up's QR code (Settings plan Task 16).
pub mod qr;
pub mod reorder;
pub mod resizable_split;
pub mod rich_text;
pub mod round_image;
pub mod settings_shell;
pub mod sideways;
// Member list ranges 7 (#195): the placeholder of a member row not loaded yet.
pub mod skeleton;
pub mod slider;
pub mod speaking_ring;
pub mod stateful;
pub mod tag_chip;
pub mod text_input;
pub mod text_selection;
mod texture;
pub mod title_bar;
pub mod tooltip;
pub mod tri_state;
pub mod trim_waveform;
pub mod user_tag;
pub mod video;
pub mod video_player;
pub mod voice_state_icons;
pub mod wallpaper;
pub mod width_switch;
pub mod window_corners;
