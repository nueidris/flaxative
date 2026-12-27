//! Placement policy for a call channel's existing message view.

use fluxer_proto::ChannelType;

/// Like the existing navigation and thread panes, the resize is clamped. A chat may
/// grow as wide as the thread panel; its initial width remains the themed member list.
pub(crate) const WIDTH_MIN: u16 = flaxative_core::ui::SIDEBAR_WIDTH_MIN;
pub(crate) const WIDTH_MAX: u16 = super::threads::panel::WIDTH_MAX;

pub(crate) fn clamp_width(width: u16) -> u16 {
    width.clamp(WIDTH_MIN, WIDTH_MAX)
}

pub(super) fn width(saved: Option<u16>, local: Option<u16>) -> u16 {
    saved.or(local).map_or_else(
        || {
            crate::widgets::resizable_split::clamped_width(
                super::member_list::panel_width(),
                WIDTH_MIN,
                WIDTH_MAX,
            )
        },
        clamp_width,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Placement {
    Hidden,
    Stacked,
    RightSidebar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sidebar {
    VoiceChat,
    Search,
    Members,
    Empty,
}

pub(super) const fn sidebar(
    placement: Placement,
    search_open: bool,
    members_available: bool,
) -> Sidebar {
    if matches!(placement, Placement::RightSidebar) {
        Sidebar::VoiceChat
    } else if search_open {
        Sidebar::Search
    } else if members_available {
        Sidebar::Members
    } else {
        Sidebar::Empty
    }
}

pub(super) const fn call_stage_visible(channel_type: Option<ChannelType>, chat_open: bool) -> bool {
    !chat_open || matches!(channel_type, Some(ChannelType::GuildVoice))
}

pub(super) const fn placement(
    channel_type: Option<ChannelType>,
    has_call: bool,
    chat_open: bool,
) -> Placement {
    if !has_call || !chat_open {
        Placement::Hidden
    } else if matches!(channel_type, Some(ChannelType::GuildVoice)) {
        Placement::RightSidebar
    } else {
        // DM and group calls keep their established compact-call-over-chat layout.
        Placement::Stacked
    }
}

/// Close voice chat and open members only when the preserved preference says they are closed.
pub(super) const fn toggle_members(member_list_open: bool) -> (bool, bool) {
    (false, !member_list_open)
}

/// The selected channel's actual type, shared by call layout, controls and shortcuts.
pub(crate) fn selected_kind(app: &flaxative_core::App) -> Option<ChannelType> {
    app.ui.selected_channel
        .and_then(|id| app.channels.by_id.get(&id))
        .map(|channel| channel.r#type)
}

pub(crate) fn is_server_voice_call(app: &flaxative_core::App) -> bool {
    selected_kind(app) == Some(ChannelType::GuildVoice)
        && app
            .ui
            .selected_channel
            .is_some_and(|id| super::call::in_channel(app, id))
}

/// A selected and currently accessible voice channel whose chat was explicitly opened
/// without joining. Unlike an active call, this never needs camera or stream state.
pub(crate) fn preview_channel(
    app: &flaxative_core::App,
    preview: Option<fluxer_proto::Snowflake>,
) -> Option<fluxer_proto::Snowflake> {
    let id = preview.filter(|id| Some(*id) == app.ui.selected_channel)?;
    let channel = app.channels.by_id.get(&id)?;
    (channel.r#type == ChannelType::GuildVoice
        && channel.guild_id.is_some_and(|guild| app.guilds.by_id.contains_key(&guild))
        && flaxative_core::selectors::sidebar::can_view(app, channel)
        && !super::call::in_channel(app, id))
    .then_some(id)
}

pub(crate) fn uses_server_chat(
    app: &flaxative_core::App,
    preview: Option<fluxer_proto::Snowflake>,
) -> bool {
    is_server_voice_call(app) || preview_channel(app, preview).is_some()
}

#[cfg(test)]
mod tests {
    use super::{
        Placement, Sidebar, call_stage_visible, placement, sidebar, toggle_members,
    };
    use fluxer_proto::ChannelType;

    #[test]
    fn right_sidebar_is_limited_to_open_active_server_voice_calls() {
        assert_eq!(
            placement(Some(ChannelType::GuildVoice), true, true),
            Placement::RightSidebar
        );
        assert_eq!(
            placement(Some(ChannelType::GuildVoice), true, false),
            Placement::Hidden
        );
        assert_eq!(
            placement(Some(ChannelType::GuildVoice), false, true),
            Placement::Hidden
        );
    }

    #[test]
    fn dm_calls_keep_the_existing_stacked_chat_layout() {
        for channel_type in [ChannelType::Dm, ChannelType::GroupDm] {
            assert_eq!(
                placement(Some(channel_type), true, true),
                Placement::Stacked
            );
        }
    }

    #[test]
    fn non_call_channels_do_not_gain_a_call_chat_panel() {
        for channel_type in [ChannelType::GuildText, ChannelType::GuildAnnouncement] {
            assert_eq!(
                placement(Some(channel_type), false, true),
                Placement::Hidden
            );
        }
        assert_eq!(placement(None, true, true), Placement::Stacked);
    }

    #[test]
    fn member_button_restores_an_open_list_or_opens_it_explicitly() {
        assert_eq!(toggle_members(true), (false, false));
        assert_eq!(toggle_members(false), (false, true));
    }

    #[test]
    fn voice_chat_takes_the_sidebar_even_while_search_is_open() {
        assert_eq!(
            sidebar(Placement::RightSidebar, true, true),
            Sidebar::VoiceChat
        );
        assert_eq!(sidebar(Placement::Hidden, true, true), Sidebar::Search);
        assert_eq!(sidebar(Placement::Hidden, false, true), Sidebar::Members);
        assert_eq!(sidebar(Placement::Hidden, false, false), Sidebar::Empty);
    }

    #[test]
    fn call_stage_visibility_tracks_the_voice_chat_layout() {
        assert!(call_stage_visible(Some(ChannelType::GuildVoice), true));
        assert!(!call_stage_visible(Some(ChannelType::Dm), true));
        assert!(!call_stage_visible(Some(ChannelType::GroupDm), true));
        assert!(call_stage_visible(Some(ChannelType::Dm), false));
    }
}
