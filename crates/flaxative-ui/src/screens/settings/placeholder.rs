//! What a tab or section shows while it is not built: its heading and [`TEXT`]. Who builds
//! it is the skeleton's owner (`flaxative_core::settings_tabs`), which the page does not show:
//! a sub-project number means nothing to the person reading it (Settings spec §14).

use flaxative_core::SettingsTab;

use super::{Message, section};
use crate::Element;

/// New string (Settings spec §14): the placeholder's one line of text.
pub const TEXT: &str = flaxative_core::product_text!("Not available in ", " yet.");

/// Draws the placeholder for `section_label` of `tab`, or for the settings of `tab` outside
/// its sections when there is none. `owner` is the sub-project that builds it; the model
/// keeps it (`Panel::Placeholder`) and the page does not draw it.
pub fn view<'a>(
    tab: SettingsTab,
    section_label: Option<&'static str>,
    _owner: u8,
) -> Element<'a, Message> {
    // A tab that is one page is named; under built sections, the rest is "Other settings".
    let title = section_label.unwrap_or(if tab.sections().is_empty() {
        tab.label()
    } else {
        "Other settings"
    });
    section(title, Some(TEXT), None)
}
