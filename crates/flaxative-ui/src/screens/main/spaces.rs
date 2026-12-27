//! The spaces a CSS theme leaves around and between the large areas of the main screen, which
//! touch each other without one.

use flaxative_core::theme_css::Part;
use iced::Padding;

use crate::theme::skin::RailSide;
use crate::theme::{DARK, Skin};

/// See the module documentation. Every space is 0 without a theme.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spaces {
    /// Around the whole screen.
    pub outer: Padding,
    /// Between the community rail and what is beside it, over it or under it.
    pub rail: f32,
    /// How much thicker the community rail is than without the theme.
    pub rail_wider: f32,
    pub rail_side: RailSide,
    /// Between the lists and the open channel.
    pub lists: f32,
    /// Over the user area.
    pub user_area: f32,
    /// The user area reaches under the community rail as well.
    pub user_area_spans: bool,
    /// Under the channel's header.
    pub header: f32,
    /// Before the member list or the search results.
    pub side: f32,
    /// Before the thread panel.
    pub thread: f32,
}

impl Spaces {
    /// The spaces of `skin`; `dms` is whether the direct message list is shown, and `searching`
    /// whether the search results take the member list's place.
    #[must_use]
    pub fn of(skin: Option<&Skin>, dms: bool, searching: bool) -> Self {
        let Some(skin) = skin else {
            return Self::default();
        };
        let column_gap = |part| skin.gaps(part).0.unwrap_or(0.0);
        let row_gap = |part| skin.gaps(part).1.unwrap_or(0.0);
        let [top, right, bottom, left] =
            skin.padding(Part::AppLayout).map(Option::unwrap_or_default);
        let (list, holder) = if dms {
            (Part::DmList, Part::DmLayout)
        } else {
            (Part::GuildNavbar, Part::GuildLayoutContent)
        };
        let side = if searching {
            Part::SearchPanel
        } else {
            Part::MemberList
        };
        let layout = skin.theme().tokens().layout;
        let rail_side = skin.rail_side();
        // A theme that turns the list of communities may have left the space in the row the
        // list stood in.
        let rail = column_gap(Part::GuildsLayout);
        let rail = if rail_side.across() {
            rail.max(row_gap(Part::GuildsLayout))
        } else {
            rail
        };
        Self {
            outer: Padding {
                top,
                right,
                bottom,
                left,
            },
            rail,
            rail_wider: skin.rail_width() - DARK.layout.guild_list_width,
            lists: column_gap(holder),
            user_area: skin.shortfall(list),
            rail_side,
            user_area_spans: rail_side == RailSide::Left
                && skin.width(Part::UserArea, 0.0)
                    >= layout.guild_list_width + layout.sidebar_width,
            header: row_gap(Part::ChannelGrid),
            side: skin.margin(side)[3].unwrap_or(0.0).max(0.0),
            thread: column_gap(Part::ThreadSplit),
        }
    }

    /// How far the open channel and its panels end before the right edge of the screen.
    #[must_use]
    pub fn after_content(&self) -> f32 {
        self.outer.right + self.rail_if(self.rail_side == RailSide::Right)
    }

    /// How far under the top edge of the screen the open channel starts.
    #[must_use]
    pub fn over_content(&self) -> f32 {
        self.outer.top + self.rail_if(self.rail_side == RailSide::Top)
    }

    /// The width the community rail takes from the lists and the open channel.
    #[must_use]
    pub fn rail_beside(&self) -> f32 {
        self.rail_if(!self.rail_side.across())
    }

    /// The thickness of the rail with the space next to it, where it `is` in the way.
    fn rail_if(&self, is: bool) -> f32 {
        if is {
            self.rail + DARK.layout.guild_list_width + self.rail_wider
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use flaxative_core::theme_css;
    use iced::Size;
    use iced::alignment::Horizontal::{Center, Left, Right};

    use super::*;
    use crate::theme::Theme;

    fn skin(css: &str) -> Arc<Skin> {
        let sheet = theme_css::Theme::parse(css).unwrap();
        Skin::new(&sheet, Theme::DARK, Size::new(1280.0, 720.0), false).unwrap()
    }

    #[test]
    fn a_theme_that_says_nothing_leaves_no_space() {
        assert_eq!(Spaces::of(None, false, false), Spaces::default());
        assert_eq!(Spaces::of(Some(&skin("")), true, true), Spaces::default());
    }

    #[test]
    fn the_spaces_follow_what_is_shown() {
        let skin = skin(
            ":root { --gap: 8px } \
             [class*='AppLayout.module__appLayout_'] { padding: var(--gap) 6px } \
             [class*='GuildsLayout.module__guildsLayoutContainer_'] { column-gap: var(--gap) } \
             [class*='GuildLayout.module__guildLayoutContent_'] { column-gap: 7px } \
             [data-flx='channel.direct-message.dm-layout.dm-layout-container'] { column-gap: 9px } \
             [class*='GuildNavbar.module__guildNavbarContainer_'] { height: calc(100% - 5px) } \
             [class*='ChannelIndexPage.module__channelGrid_'] { row-gap: 4px } \
             [class*='ChannelIndexPage.module__searchPanel_'] { margin-left: 3px } \
             [data-flx='app.guilds-layout.user-area-wrapper'] { \
               width: calc(var(--layout-guild-list-width) + var(--layout-sidebar-width) + var(--gap)) }",
        );
        let community = Spaces::of(Some(&skin), false, true);
        assert_eq!(
            community,
            Spaces {
                outer: Padding::from([8.0, 6.0]),
                rail: 8.0,
                rail_wider: 0.0,
                rail_side: RailSide::Left,
                lists: 7.0,
                user_area: 5.0,
                user_area_spans: true,
                header: 4.0,
                side: 3.0,
                thread: 0.0,
            }
        );
        let dms = Spaces::of(Some(&skin), true, false);
        assert_eq!((dms.lists, dms.user_area, dms.side), (9.0, 0.0, 0.0));
        assert_eq!(dms.after_content(), 6.0);
    }

    #[test]
    fn a_rail_on_the_right_is_past_the_content_and_not_over_the_user_area() {
        let skin = skin(
            "[class*='AppLayout.module__appLayout_'] { padding: 6px } \
             [class*='GuildsLayout.module__guildsLayoutContainer_'] { \
               flex-direction: row-reverse; column-gap: 8px } \
             [data-flx='app.guilds-layout.user-area-wrapper'] { width: 900px }",
        );
        let spaces = Spaces::of(Some(&skin), false, false);
        assert!(spaces.rail_side == RailSide::Right && !spaces.user_area_spans);
        let rail = 8.0 + DARK.layout.guild_list_width;
        assert_eq!(spaces.after_content(), 6.0 + rail);
        assert_eq!(spaces.over_content(), 6.0);
        assert_eq!(spaces.rail_beside(), rail);
    }

    #[test]
    fn a_theme_makes_the_rail_at_a_side_wider_or_narrower() {
        let rail = |css: &str| {
            let skin = skin(&format!(
                "[class*='GuildsLayout.module__guildListScrollerWrapper_'] {{ {css} }}"
            ));
            Spaces::of(Some(&skin), false, false).rail_beside()
        };
        assert_eq!(rail("width: 90px"), 90.0);
        assert_eq!(rail("width: 90px; max-width: 60px"), 60.0);
        assert_eq!(rail("width: 5px"), DARK.layout.guild_icon);
        for unused in ["width: 100%", "width: auto", "height: 60px"] {
            assert_eq!(rail(unused), DARK.layout.guild_list_width, "{unused}");
        }
        // Lying on its side, the rail has the width of the screen.
        assert_eq!(rail("width: 90px; rotate: -90deg"), 0.0);
        let lying = skin(
            "[class*='GuildsLayout.module__guildListScrollerWrapper_'] { \
               width: 90px; rotate: -90deg }",
        );
        assert_eq!(lying.rail_width(), DARK.layout.guild_list_width);
    }

    #[test]
    fn a_rail_across_the_screen_is_over_the_content_or_under_it() {
        let spaces = |css: &str| {
            let skin = skin(&format!(
                "[class*='AppLayout.module__appLayout_'] {{ padding: 6px }} \
                 [class*='GuildsLayout.module__guildsLayoutContainer_'] {{ gap: 5px 8px; {css} }} \
                 [data-flx='app.guilds-layout.user-area-wrapper'] {{ width: 900px }}"
            ));
            Spaces::of(Some(&skin), false, false)
        };
        let top = spaces("flex-direction: column");
        assert!(top.rail_side == RailSide::Top && !top.user_area_spans);
        assert_eq!(top.over_content(), 6.0 + 8.0 + DARK.layout.guild_list_width);
        assert_eq!((top.after_content(), top.rail_beside()), (6.0, 0.0));
        let bottom = spaces("flex-direction: column-reverse");
        assert_eq!(bottom.rail_side, RailSide::Bottom);
        assert_eq!((bottom.over_content(), bottom.rail_beside()), (6.0, 0.0));
    }

    #[test]
    fn a_list_of_communities_lies_down_when_it_is_turned() {
        let row = |css: &str| {
            let skin = skin(&format!(
                "[class*='GuildsLayout.module__guildListScrollerWrapper_'] {{ {css} }}"
            ));
            (skin.rail_side(), skin.rail_row())
        };
        let (side, stands) = row("rotate: -90deg");
        assert_eq!(side, RailSide::Top);
        assert_eq!((stands.reversed, stands.align), (false, Left));
        let (_, stands) = row("transform: rotate(90deg)");
        assert_eq!((stands.reversed, stands.align), (true, Right));
        let (_, stands) = row("transform: rotate(90deg); justify-content: end");
        assert_eq!((stands.reversed, stands.align), (true, Left));
        let (_, stands) = row("rotate: -90deg; justify-content: safe center");
        assert_eq!((stands.reversed, stands.align), (false, Center));
        assert_eq!(row("rotate: 180deg").0, RailSide::Left);
    }
}
