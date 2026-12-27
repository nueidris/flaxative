//! The icon set, embedded in the binary.
//!
//! The web app draws its icons with `@phosphor-icons/react` (default weight `fill`, see
//! `fork:fluxer_app/src/app/App.tsx`). The SVGs in `assets/icons/` are that package's path
//! data for the icons the screens use, one file per icon and weight, on Phosphor's
//! 256×256 grid with `fill="currentColor"`. Licence: `assets/icons/LICENSE-PHOSPHOR.txt`.
//! The channel icons are the fork's own SVGs (AGPL-3.0-or-later, see `assets/icons/README.md`);
//! [`for_channel`] maps the store's `ChannelIcon` to them.
//!
//! Icons are monochrome: colour them through the `svg` widget's style (`svg::Style::color`).

use std::sync::OnceLock;

use flaxative_core::selectors::sidebar::ChannelIcon;
use iced::widget::svg::Handle;

macro_rules! icons {
    ($($(#[$doc:meta])* $variant:ident => $file:literal),+ $(,)?) => {
        /// An icon of the bundled set.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum IconName {
            $($(#[$doc])* $variant),+
        }

        impl IconName {
            /// Every icon, in declaration order.
            pub const ALL: &'static [IconName] = &[$(IconName::$variant),+];

            /// The icon's SVG document.
            pub const fn bytes(self) -> &'static [u8] {
                match self {
                    $(IconName::$variant => {
                        include_bytes!(concat!("../../assets/icons/", $file, ".svg"))
                    })+
                }
            }
        }
    };
}

icons! {
    /// Text channel.
    Hash => "hash-bold",
    /// Voice channel; the rail's voice badge for plain voice.
    SpeakerHigh => "speaker-high-fill",
    /// Announcement channel.
    Megaphone => "megaphone-fill",
    /// Restricted channel.
    Lock => "lock-fill",
    /// Expanded category, dropdown.
    CaretDown => "caret-down-bold",
    /// Collapsed category.
    CaretRight => "caret-right-bold",
    /// Settings.
    Gear => "gear-fill",
    /// Member list toggle.
    Users => "users-fill",
    /// Invite, add friend.
    UserPlus => "user-plus-fill",
    /// Add.
    Plus => "plus-bold",
    /// Composer attach button.
    PlusCircle => "plus-circle-fill",
    /// Close, dismiss.
    X => "x-bold",
    /// Confirm, selected.
    Check => "check-bold",
    /// Search.
    MagnifyingGlass => "magnifying-glass-bold",
    /// Mentions.
    At => "at-bold",
    /// Notifications.
    Bell => "bell-fill",
    /// Muted notifications.
    BellSlash => "bell-slash-fill",
    /// A category in the notification overrides (`FolderIcon`, Daily use 30).
    Folder => "folder-fill",
    /// "Create category" of the guild and channel list menus (`CreateCategoryIcon`).
    FolderPlus => "folder-plus-fill",
    /// Pinned messages.
    PushPin => "push-pin-fill",
    /// Emoji picker.
    Smiley => "smiley-fill",
    /// Send message.
    PaperPlaneRight => "paper-plane-right-fill",
    /// Attachment.
    Paperclip => "paperclip-bold",
    /// Microphone on.
    Microphone => "microphone-fill",
    /// Microphone muted.
    MicrophoneSlash => "microphone-slash-fill",
    /// Output device, deafen.
    Headphones => "headphones-fill",
    /// Call.
    Phone => "phone-fill",
    /// A missed call: [`IconName::Phone`] flipped left to right (`CallMessage.module.css`
    /// `.iconMissed { transform: scaleX(-1) }`).
    PhoneMirrored => "phone-fill-mirrored",
    /// Log out.
    SignOut => "sign-out-fill",
    /// Warning.
    Warning => "warning-fill",
    /// Error.
    WarningCircle => "warning-circle-fill",
    /// Show password.
    Eye => "eye-fill",
    /// Hide password.
    EyeSlash => "eye-slash-fill",
    /// Jump to present.
    ArrowDown => "arrow-down-bold",
    /// Reply.
    ArrowBendUpLeft => "arrow-bend-up-left-fill",
    /// More actions.
    DotsThree => "dots-three-bold",
    /// Delete.
    Trash => "trash-fill",
    /// Edit.
    PencilSimple => "pencil-simple-fill",
    /// The wave mark of the application icon, drawn on a `--brand-primary` disc.
    FluxerMark => "fluxer-mark",
    /// Guild owner.
    Crown => "crown-fill",
    /// Home.
    House => "house-fill",
    /// Discovery.
    Compass => "compass-fill",
    /// Direct messages.
    ChatTeardrop => "chat-teardrop-fill",
    /// Help.
    Question => "question-fill",
    /// Deafened, in a voice participant's row.
    SpeakerSlash => "speaker-slash-fill",
    /// Camera on, in a voice participant's row.
    VideoCamera => "video-camera-fill",
    /// A voice connection from a desktop client.
    Desktop => "desktop-regular",
    /// A voice connection from a mobile client.
    DeviceMobile => "device-mobile-regular",
    PhoneX => "phone-x-fill",
    ArrowClockwise => "arrow-clockwise-bold",
    /// Soundboard, in the call's control bar.
    MusicNotes => "music-notes-fill",
    /// The disabled camera button of the call's control bar.
    CameraSlash => "camera-slash-fill",
    /// The screen share buttons of the call's control bar and the connection panel.
    MonitorPlay => "monitor-play-fill",
    /// A starred sound of the soundboard, and the favourites section's title.
    StarFill => "star-fill",
    /// A sound that is not starred.
    StarBold => "star-bold",
    /// "Start mic test" (`MicTestSection.tsx`).
    Play => "play-fill",
    /// "Stop mic test".
    Stop => "stop-fill",
    /// The header of the incoming-call prompt.
    PhoneIncoming => "phone-incoming-fill",
    /// The own stream tile while its preview is paused or what is shared is not updating.
    Pause => "pause-fill",
    /// The video player's mute button while muted or at volume 0 (`getVolumeIcon` of
    /// `MediaVolumeControl.tsx`).
    SpeakerX => "speaker-x-fill",
    /// The video player's mute button below a third of the volume.
    SpeakerNone => "speaker-none-fill",
    /// The video player's mute button below two thirds of the volume.
    SpeakerLow => "speaker-low-fill",
    /// The premium badge of the stream settings menu (`AtomIcon`, 12 px).
    Atom => "atom-fill",
    /// The source picker's "Applications" tab and its window cards (`AppWindowIcon`).
    AppWindow => "app-window-fill",
    /// The source picker's "Entire screen" tab and its screen cards (`MonitorIcon`).
    Monitor => "monitor-fill",
    /// The focused stream's participants toggle while the participants are hidden
    /// (`CaretUpIcon weight="bold"`).
    CaretUp => "caret-up-bold",
    /// "Enter fullscreen" of the call's corner controls (`CornersOutIcon weight="bold"`).
    CornersOut => "corners-out-bold",
    /// "Exit fullscreen" (`CornersInIcon weight="bold"`).
    CornersIn => "corners-in-bold",
    /// "Back to call" of the picture-in-picture overlay (`ArrowLeftIcon weight="bold"`).
    ArrowLeft => "arrow-left-bold",
    /// The fullscreen members toggle (`UsersIcon weight="bold"`).
    UsersBold => "users-bold",
    /// "Edit group" of a group DM's welcome (`NotePencilIcon weight="bold"`).
    NotePencilBold => "note-pencil-bold",
    /// Download of an attachment and in the lightbox (`DownloadSimpleIcon weight="bold"`).
    DownloadSimple => "download-simple-bold",
    /// File cards by extension (`AttachmentFile.tsx`, `getFileTypeIcon`).
    File => "file-fill",
    FileImage => "file-image-fill",
    FilePdf => "file-pdf-fill",
    FileText => "file-text-fill",
    FileArchive => "file-archive-fill",
    FileAudio => "file-audio-fill",
    FileVideo => "file-video-fill",
    FileCode => "file-code-fill",
    FileXls => "file-xls-fill",
    FilePpt => "file-ppt-fill",
    /// The lightbox toolbar (`MediaControls.tsx`, all `weight="bold"`): "Open in browser".
    ArrowSquareOutBold => "arrow-square-out-bold",
    /// "Copy link".
    Link => "link-bold",
    /// "Rotate counterclockwise".
    ArrowCounterClockwise => "arrow-counter-clockwise-bold",
    /// "Reset media position".
    ArrowsInSimple => "arrows-in-simple-bold",
    /// "Zoom in".
    MagnifyingGlassPlus => "magnifying-glass-plus-bold",
    /// "Zoom out".
    MagnifyingGlassMinus => "magnifying-glass-minus-bold",
    /// "Reply to message"; a reply whose message is gone or did not load
    /// (`ArrowBendUpLeftIcon weight="bold"`, `ReplyPreview.tsx`).
    ArrowBendUpLeftBold => "arrow-bend-up-left-bold",
    /// "Forward media"; "Forwarded" (`ArrowBendUpRightIcon weight="bold"`,
    /// `MessageAttachments.tsx`).
    ArrowBendUpRightBold => "arrow-bend-up-right-bold",
    /// "Previous attachment".
    CaretLeft => "caret-left-bold",
    /// "Open in new tab" of a YouTube embed (`ArrowSquareOutIcon`).
    ArrowSquareOut => "arrow-square-out-fill",
    /// A member joined, a channel was followed (`ArrowRightIcon weight="bold"`).
    ArrowRightBold => "arrow-right-bold",
    /// Someone was added to a group DM; "Add friends to group" of a group DM's welcome
    /// (`UserPlusIcon weight="bold"`).
    UserPlusBold => "user-plus-bold",
    /// Someone left or was removed from a group DM (`UserMinusIcon weight="bold"`).
    UserMinusBold => "user-minus-bold",
    /// The channel was renamed (`PencilSimpleIcon weight="bold"`).
    PencilSimpleBold => "pencil-simple-bold",
    /// The channel icon changed (`ImageSquareIcon weight="bold"`).
    ImageSquareBold => "image-square-bold",
    /// A thread was started (`ChatsIcon weight="bold"`, `ThreadSystemMessages.tsx`).
    ChatsBold => "chats-bold",
    /// A thread: the side panel's header, the create pane's disc (`ChatsIcon`,
    /// `ThreadSidePanel.tsx`, `ThreadCreatePane.tsx`), and the hover bar's "Create thread"
    /// (`CreateThreadIcon`: `ChatsIcon weight="fill"`).
    Chats => "chats-fill",
    /// "Open in full view" of the thread side panel (`ArrowsOutSimpleIcon`).
    ArrowsOutSimple => "arrows-out-simple-fill",
    /// The empty states of the pins popout and the inbox (`SparkleIcon`).
    Sparkle => "sparkle-fill",
    /// The "Most relevant" sort of the search results (`SparkleIcon weight="bold"`).
    SparkleBold => "sparkle-bold",
    /// The end states of the pins popout and the inbox (`FlagCheckeredIcon`).
    FlagCheckered => "flag-checkered-fill",
    /// The inbox's "Bookmarks" tab and the hover bar's bookmark (`BookmarkSimpleIcon`).
    BookmarkSimple => "bookmark-simple-fill",
    /// The "Newest" sort (`ClockClockwiseIcon weight="bold"`).
    ClockClockwiseBold => "clock-clockwise-bold",
    /// The "Oldest" sort (`ClockCounterClockwiseIcon weight="bold"`).
    ClockCounterClockwiseBold => "clock-counter-clockwise-bold",
    /// The "All DMs" search scope (`ChatCircleIcon weight="bold"`).
    ChatCircleBold => "chat-circle-bold",
    /// The "Open DMs" search scope (`ChatCenteredDotsIcon weight="bold"`).
    ChatCenteredDotsBold => "chat-centered-dots-bold",
    /// The "All communities" search scope (`GlobeIcon weight="bold"`).
    GlobeBold => "globe-bold",
    /// "Indexing channel" (`CircleNotchIcon`, `SearchResultsStateViews.tsx`).
    CircleNotch => "circle-notch-fill",
    /// "No results" (`MagnifyingGlassIcon`, `SearchResultsStateViews.tsx`).
    MagnifyingGlassFill => "magnifying-glass-fill",
    /// The header's inbox button: the fork's own `InboxIcon.tsx`, scaled onto the 256 grid.
    Inbox => "inbox",
    /// The composer's GIF button (`GifIcon`).
    Gif => "gif-fill",
    /// The image source picker's "Upload a file" card (`UploadSimpleIcon weight="bold"`,
    /// `AssetSourceModal.tsx`).
    UploadSimpleBold => "upload-simple-bold",
    /// The date and time field's calendar button (`CalendarBlankIcon`,
    /// `DateTimePickerField.tsx`).
    CalendarBlank => "calendar-blank-fill",
    /// The composer's saved-media button (`ImageSquareIcon`).
    ImageSquare => "image-square-fill",
    /// The composer's sticker button (`StickerIcon`).
    Sticker => "sticker-fill",
    /// The composer's plus button (`PlusIcon`).
    PlusFill => "plus-fill",
    /// The slowmode indicator of the composer's status rail (`ClockIcon`, 12 px).
    Clock => "clock-fill",
    /// "Cancel reply" in the reply bar (`XCircleIcon`).
    XCircle => "x-circle-fill",
    /// "Edit attachment" on an upload tray tile (`PencilIcon`).
    Pencil => "pencil-fill",
    /// An archive in the upload tray (`FileZipIcon`).
    FileZip => "file-zip-fill",
    /// The drop overlay's direct-upload indicator (`ArrowFatUpIcon`).
    ArrowFatUp => "arrow-fat-up-fill",
    /// The emoji picker's "Nature" category (`LeafIcon`, `UnicodeEmojis.getCategoryIcon`).
    Leaf => "leaf-fill",
    /// The emoji picker's "Food & Drink" category (`BowlFoodIcon`).
    BowlFood => "bowl-food-fill",
    /// The emoji picker's "Activities" category (`GameControllerIcon`).
    GameController => "game-controller-fill",
    /// The emoji picker's "Travel & Places" category (`BicycleIcon`).
    Bicycle => "bicycle-fill",
    /// The emoji picker's "Objects" category (`MagnetIcon`).
    Magnet => "magnet-fill",
    /// The emoji picker's "Symbols" category (`HeartIcon`).
    Heart => "heart-fill",
    /// The emoji picker's "Flags" category (`FlagIcon`).
    Flag => "flag-fill",
    /// The pickers' empty states (`SmileySadIcon weight="duotone"`).
    SmileySad => "smiley-sad-duotone",
    /// The saved media's "Images" filter (`ImageIcon`).
    ImageFill => "image-fill",
    /// The saved media's "Audio" filter (`MusicNoteIcon`).
    MusicNote => "music-note-fill",
    /// The hover bar's "Forward" (`ForwardIcon`: `ArrowBendUpRightIcon weight="fill"`).
    ArrowBendUpRight => "arrow-bend-up-right-fill",
    /// The hover bar's "Copy message ID" (`CopyIdIcon`: `SnowflakeIcon weight="regular"`).
    Snowflake => "snowflake-regular",
    /// The hover bar's "Try again" (`RetryIcon`: `ArrowsClockwiseIcon weight="fill"`).
    ArrowsClockwise => "arrows-clockwise-fill",
    /// The hover bar's "Mark as unread" (`MarkAsUnreadIcon`: `EnvelopeOpenIcon weight="fill"`).
    EnvelopeOpen => "envelope-open-fill",
    /// The fork's channel icons (`feat/ui/components/icons/*ChannelIcon.tsx`, spec §18.2;
    /// `assets/icons/README.md`): a text channel, then its locked and mature variants.
    TextChannel => "text-channel",
    LockedTextChannel => "locked-text-channel",
    MatureTextChannel => "mature-text-channel",
    /// An announcement channel and its variants.
    AnnouncementChannel => "announcement-channel",
    LockedAnnouncementChannel => "locked-announcement-channel",
    MatureAnnouncementChannel => "mature-announcement-channel",
    /// A voice channel and its variants: locked, mature, one the user may not connect to,
    /// and the end-to-end encrypted call this client is in.
    VoiceChannel => "voice-channel",
    LockedVoiceChannel => "locked-voice-channel",
    MatureVoiceChannel => "mature-voice-channel",
    NoConnectChannel => "no-connect-channel",
    EncryptedVoiceChannel => "encrypted-voice-channel",
    /// A link channel and its variants.
    LinkChannel => "link-channel",
    LockedLinkChannel => "locked-link-channel",
    MatureLinkChannel => "mature-link-channel",
    /// A forum channel and its locked variant (there is no mature one).
    ForumChannel => "forum-channel",
    LockedForumChannel => "locked-forum-channel",
    /// A media channel (`ImagesSquareIcon`).
    ImagesSquare => "images-square-fill",
    /// The personal notes entry of the DM list (`NotePencilIcon weight="fill"`).
    NotePencil => "note-pencil-fill",
    /// The GIF picker's "Trending GIFs" tile (`TrendUpIcon`).
    TrendUp => "trend-up-regular",
    /// The GIF picker's "Back to GIF categories" (`ArrowLeftIcon weight="regular"`).
    ArrowLeftRegular => "arrow-left-regular",
    /// The locked-thread notice in place of the composer (`LockSimpleIcon`,
    /// `ThreadComposerArea.tsx`).
    LockSimple => "lock-simple-fill",
    /// The closed-thread notice over the composer (`ArchiveIcon`, `ThreadComposerArea.tsx`).
    Archive => "archive-fill",
    /// The forum's "Post guidelines" toggle (`InfoIcon`, `ForumChannelView.tsx`).
    Info => "info-fill",
    /// The forum's "Sort & view" pill (`SortAscendingIcon weight="bold"`).
    SortAscending => "sort-ascending-bold",
    /// A pinned forum post, "Pin post" (`PushPinSimpleIcon`).
    PushPinSimple => "push-pin-simple-fill",
    /// "Unpin post" (`PushPinSimpleSlashIcon`).
    PushPinSimpleSlash => "push-pin-simple-slash-fill",
    /// A post card's message count and empty media (`ChatCircleIcon`).
    ChatCircle => "chat-circle-fill",
    /// The empty forum (`ChatsTeardropIcon`).
    ChatsTeardrop => "chats-teardrop-fill",
    /// "Copy post link" (`LinkSimpleIcon weight="bold"`).
    LinkSimpleBold => "link-simple-bold",
    /// "Follow" a post (`BellIcon weight="bold"`).
    BellBold => "bell-bold",
    /// "React to post" (`SmileyIcon weight="bold"`).
    SmileyBold => "smiley-bold",
    /// "Edit tags" (`TagIcon`).
    Tag => "tag-fill",
    /// The new-post composer's "Add tags" (`TagIcon weight="bold"`).
    TagBold => "tag-bold",
    /// The new-post composer's "Preview" (`EyeIcon weight="bold"`).
    EyeBold => "eye-bold",
    /// "Follow channel" of the channel menu and the announcement "Follow" barrier over the
    /// composer (`MegaphoneSimpleIcon weight="fill"`, `BarrierComponents.tsx`).
    MegaphoneSimple => "megaphone-simple-fill",
    /// "Open link" of a link channel's menu (`OpenLinkIcon`: `ArrowSquareOutIcon
    /// weight="regular"`).
    ArrowSquareOutRegular => "arrow-square-out-regular",
    /// The friends page's title and empty states, the DM list's "Friends" (`UsersThreeIcon`).
    UsersThree => "users-three-fill",
    /// The status popout's "Switch accounts" (`UsersThreeIcon weight="bold"`).
    UsersThreeBold => "users-three-bold",
    /// The "Add friend" hero (`UserCirclePlusIcon`).
    UserCirclePlus => "user-circle-plus-fill",
    /// "Edit community profile" of the guild menu (`EditProfileIcon`: `UserCircleIcon` fill).
    UserCircle => "user-circle-fill",
    /// A friend row's "More" and a blocked user's more button
    /// (`DotsThreeVerticalIcon weight="bold"`).
    DotsThreeVerticalBold => "dots-three-vertical-bold",
    /// "No blocked users" (`ProhibitIcon`).
    Prohibit => "prohibit-fill",
    /// "Delete attachment" in the lightbox and an attachment's hover toolbar
    /// (`TrashIcon weight="bold"`, Daily use 37a).
    TrashBold => "trash-bold",
    /// "Copy media to clipboard" (`CopySimpleIcon weight="bold"`).
    CopySimpleBold => "copy-simple-bold",
    /// The audio player's "Add to favorites" (`StarIcon weight="regular"`).
    StarRegular => "star-regular",
    /// The user menus' "View profile" (`ViewProfileIcon`: `UserIcon` fill).
    User => "user-fill",
    /// The user menus' "Remove friend" (`RemoveFriendIcon`: `UserMinusIcon` fill).
    UserMinus => "user-minus-fill",
    /// The user menus' "Accept friend request" (`AcceptFriendRequestIcon`: `CheckCircleIcon`).
    CheckCircle => "check-circle-fill",
    /// The full profile's "Cancel friend request" (`ClockCounterClockwiseIcon`, #629).
    ClockCounterClockwise => "clock-counter-clockwise-fill",
    /// The full profile's "Copy username" (`CopyIcon`, #629).
    Copy => "copy-fill",
    /// The full profile's "Copy user ID" (`IdentificationCardIcon`, #629).
    IdentificationCard => "identification-card-fill",
    /// The full profile's "View global profile" / "View community profile" (`GlobeIcon`,
    /// #629).
    Globe => "globe-fill",
    /// The status popout's "Set a custom status" (`SmileyIcon weight="regular"`).
    SmileyRegular => "smiley-regular",
    /// The status popout's "Copy user ID" (`IdentificationBadgeIcon weight="bold"`).
    IdentificationBadgeBold => "identification-badge-bold",
    /// The status popout's "Edit profile" (`PencilIcon weight="bold"`).
    PencilBold => "pencil-bold",
    /// The timeout barrier over the composer (`TimerIcon`, `BarrierComponents.tsx`).
    Timer => "timer-fill",
    /// A domain connection's globe (`GlobeSimpleIcon`, Daily use 38).
    GlobeSimple => "globe-simple-fill",
    /// The voice activity card's chevron between the community and the channel.
    CaretRightFill => "caret-right-fill",
    /// A Bluesky connection (`BlueskyIcon`, the fork's own; drawn in its own colour).
    Bluesky => "bluesky",
    /// Community settings → "Roles" (`ShieldIcon`, `GuildSettingsConstants.ts`).
    Shield => "shield-fill",
    /// Community settings → "Moderation" (`HammerIcon`).
    Hammer => "hammer-fill",
    /// Community settings → "Invites" (`TicketIcon`).
    Ticket => "ticket-fill",
    /// The permission buttons' "Neutral (inherit)" (`MinusIcon weight="bold"`,
    /// `PermissionComponents.tsx`).
    MinusBold => "minus-bold",
    /// The colour field's swatch (`EyedropperIcon weight="fill"`, `ColorPickerField.tsx`).
    Eyedropper => "eyedropper-fill",
    /// "Duplicate channel" (`CopyIcon`: `CopySimpleIcon` fill, `ContextMenuIcons.tsx`).
    CopySimple => "copy-simple-fill",
    /// "Kick member" (`KickMemberIcon`: `BootIcon` fill).
    Boot => "boot-fill",
    /// "Ban member" (`BanMemberIcon`: `GavelIcon` fill).
    Gavel => "gavel-fill",
    /// An invite row's "Copy invite link" (`ClipboardIcon`, `InviteListItem.tsx`).
    ClipboardFill => "clipboard-fill",
    /// A banned user's "Revoke ban" (`RevokeBanIcon`: `ProhibitIcon weight="bold"`).
    ProhibitBold => "prohibit-bold",
    /// A column's filter on the members page (`FunnelIcon weight="bold"`,
    /// `MembersTableHeaderRow.tsx`), and while its filter is set (`weight="fill"`).
    FunnelBold => "funnel-bold",
    FunnelFill => "funnel-fill",
    /// The Roles tab's "Back to settings" (`ArrowLeftIcon`, `DesktopEntitySettingsView.tsx`).
    ArrowLeftFill => "arrow-left-fill",
    /// "Back to roles" above the tabs (`ArrowRightIcon`).
    ArrowRightFill => "arrow-right-fill",
    /// The camera button while the camera is on (`CameraIcon`, `VoiceControlBar.tsx`).
    Camera => "camera-fill",
    /// A camera disabled locally, over the avatar of its tile (`VideoCameraSlashIcon`,
    /// `VoiceParticipantTile.tsx`).
    VideoCameraSlash => "video-camera-slash-fill",
    /// The title bar's "Maximize window" (#1500; `SquareIcon weight="bold"`,
    /// `NativeWindowControls.tsx`); its other buttons are [`IconName::MinusBold`],
    /// [`IconName::CopySimpleBold`] and [`IconName::X`].
    SquareBold => "square-bold",
    /// Everything about polls (`ChartBarHorizontalIcon`), drawn for this client.
    Poll => "poll",
}

/// The icon of a channel row, header or chip (`getIcon`,
/// `fork:fluxer_app/src/features/channel/utils/ChannelUtils.tsx:109-189`): personal notes
/// are the bold `NotePencil` (the DM list's entry is the fill one, [`IconName::NotePencil`]).
#[must_use]
pub const fn for_channel(icon: ChannelIcon) -> IconName {
    match icon {
        ChannelIcon::Text => IconName::TextChannel,
        ChannelIcon::TextLocked => IconName::LockedTextChannel,
        ChannelIcon::TextMature => IconName::MatureTextChannel,
        ChannelIcon::Announcement => IconName::AnnouncementChannel,
        ChannelIcon::AnnouncementLocked => IconName::LockedAnnouncementChannel,
        ChannelIcon::AnnouncementMature => IconName::MatureAnnouncementChannel,
        ChannelIcon::Voice => IconName::VoiceChannel,
        ChannelIcon::VoiceLocked => IconName::LockedVoiceChannel,
        ChannelIcon::VoiceMature => IconName::MatureVoiceChannel,
        ChannelIcon::VoiceNoConnect => IconName::NoConnectChannel,
        ChannelIcon::VoiceEncrypted => IconName::EncryptedVoiceChannel,
        ChannelIcon::Link => IconName::LinkChannel,
        ChannelIcon::LinkLocked => IconName::LockedLinkChannel,
        ChannelIcon::LinkMature => IconName::MatureLinkChannel,
        ChannelIcon::Forum => IconName::ForumChannel,
        ChannelIcon::ForumLocked => IconName::LockedForumChannel,
        ChannelIcon::Media => IconName::ImagesSquare,
        ChannelIcon::Thread => IconName::Chats,
        ChannelIcon::Notes => IconName::NotePencilBold,
        ChannelIcon::Category => IconName::CaretDown,
    }
}

/// A voice channel's icon, whatever its variant.
#[must_use]
pub const fn is_voice(icon: ChannelIcon) -> bool {
    matches!(
        icon,
        ChannelIcon::Voice
            | ChannelIcon::VoiceLocked
            | ChannelIcon::VoiceMature
            | ChannelIcon::VoiceNoConnect
            | ChannelIcon::VoiceEncrypted
    )
}

/// The icon as a handle for iced's `svg` widget.
///
/// Handles are created once and shared, so every use of an icon has the same handle id and
/// the renderer rasterises it once per size.
pub fn svg(name: IconName) -> Handle {
    static HANDLES: OnceLock<Vec<Handle>> = OnceLock::new();
    let handles = HANDLES.get_or_init(|| {
        IconName::ALL
            .iter()
            .map(|icon| Handle::from_memory(icon.bytes()))
            .collect()
    });
    // `ALL` lists the variants in declaration order, so the discriminant is the index.
    handles[name as usize].clone()
}
