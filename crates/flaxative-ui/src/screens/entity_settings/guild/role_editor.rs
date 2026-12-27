//! The role editor of the Roles tab: its display fields (Server administration spec §3.4;
//! `GT/guild_roles_tab/RoleEditor.tsx`, `GuildRolesTab.module.css`).
//!
//! ```text
//! Edit "Helpers"                                   [trash Delete role]
//! Configure role settings and permissions
//! DISPLAY
//! Role name                          Role color
//! [Helpers                      ]    [swatch][#2ecc71        ]
//!                                    Type a color (hex, rgb(), hsl(), or name) …
//! Show this role separately                                  (switch)
//! Lists members with this role in their own section in the member list.
//! Allow mentions for this role                                (switch)
//! Members with the "Mention @everyone, @here, and All Roles" permission …
//! Use this button to quickly clear all permissions.       [Clear permissions]
//! PERMISSIONS
//! [ (glass) Search permissions                                        ]
//! GENERAL COMMUNITY PERMISSIONS                    (the store's groups and switches,
//! Administrator                            (switch)  `permission_list`)
//! …
//! ```
//!
//! What it shows is the store's [`RoleEditorModel`], the role as edited. @everyone has no
//! name, switches or "Delete role" (the server ignores them for it); its colour stays, as
//! the original's. A role the user may not edit (locked, or no MANAGE_ROLES) shows its fields
//! disabled, as the original (`disabled={selectedRoleLocked || !canManageRoles}`); the
//! list's lock and its tooltip say why. A permission switch that cannot be flipped is
//! disabled with the store's reason as its tooltip (`getPermissionDisabledReason`). The
//! role icon field is sub-project 10's (spec §3.1
//! row 18).

use flaxative_core::admin::perm_spec::{self, PermissionScope};
use flaxative_core::admin::roles::{CLEAR_PERMISSIONS, DELETE_ROLE, RoleEditorModel};
use fluxer_proto::Permissions;
use iced::widget::text::Wrapping;
use iced::widget::{Column, button, column, container, row, space, svg, text, toggler};
use iced::{Center, Fill, Padding, Pixels};

use super::roles::{Message, SMALL_HEIGHT};
use crate::Element;
use crate::screens::entity_settings::permission_list::{
    self, CLEAR_HELP, Control, Editor, PERMISSIONS, SEARCH_PERMISSIONS,
};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::color_field::{self, ROLE_COLOR};
use crate::widgets::form;
use crate::widgets::text_input::{field, synced};

/// `CONFIGURE_ROLE_SETTINGS…`: under the title.
pub const CONFIGURE: &str = "Configure role settings and permissions";
/// The section subtitle (`.sectionSubtitle`, drawn uppercase).
pub const DISPLAY: &str = "Display";
/// `ROLE_NAME_DESCRIPTOR`.
pub const ROLE_NAME: &str = "Role name";
/// `SHOW_THIS_ROLE_SEPARATELY_DESCRIPTOR` and its helper text.
pub const SHOW_SEPARATELY: &str = "Show this role separately";
pub const SHOW_SEPARATELY_DESCRIPTION: &str =
    "Lists members with this role in their own section in the member list.";
/// `ALLOW_MENTIONS_FOR_THIS_ROLE_DESCRIPTOR`; its helper text is [`allow_mentions_description`].
pub const ALLOW_MENTIONS: &str = "Allow mentions for this role";

/// The editor's title: `Edit "{name}"`.
#[must_use]
pub fn title(name: &str) -> String {
    format!("Edit \"{name}\"")
}

/// `MEMBERS_WITH_THE_PERMISSION_CAN_ALWAYS_MENTION_ROLES_DESCRIPTOR` with the Mention
/// Everyone permission's title.
#[must_use]
pub fn allow_mentions_description() -> String {
    let label =
        perm_spec::title(Permissions::MENTION_EVERYONE, PermissionScope::Guild).unwrap_or("");
    format!(
        "Members with the \"{label}\" permission can always mention roles, regardless of this setting."
    )
}

/// `.rightScroller { gap: 1rem; padding-top: 1.25rem; padding-bottom: 1.5rem }`.
const GAP: f32 = 16.0;
const PADDING_TOP: f32 = 20.0;
const PADDING_BOTTOM: f32 = 24.0;
/// `.sectionTitle { font-size: 1.125rem; margin-bottom: 0.25rem }`, `.subtleText { 0.8125rem }`,
/// `.sectionHeader { gap: 0.5rem }`, `.sectionRow { gap: 0.75rem }`.
const TITLE_SIZE: f32 = 18.0;
const TITLE_MARGIN: f32 = 4.0;
const SUBTLE_SIZE: f32 = 13.0;
const HEADER_GAP: f32 = 8.0;
const SECTION_ROW_GAP: f32 = 12.0;
/// `.sectionSubtitle { font-size: 0.75rem; margin: 1rem 0 0.625rem }`.
const SUBTITLE_SIZE: f32 = 12.0;
const SUBTITLE_MARGIN_TOP: f32 = 16.0;
const SUBTITLE_MARGIN_BOTTOM: f32 = 10.0;
/// `.displayRow { gap: 1rem }`; `.colorField { min-width: 12.5rem }`, as wide as its helper
/// text on one line.
const DISPLAY_GAP: f32 = 16.0;
const COLOR_WIDTH: f32 = 340.0;
/// `.settingsGroup { gap: 0.75rem; margin: 0.75rem 0 }`.
const SWITCHES_GAP: f32 = 12.0;
/// The `Button small`'s label, and "Delete role"'s `TrashIcon` (`size={remFromPx(18)}`).
const TRASH_ICON: f32 = 18.0;
const BUTTON_LABEL_SIZE: f32 = 13.0;

/// The editor of `editor`'s role: its display fields, then its permission list.
pub fn view<'a>(editor: &RoleEditorModel) -> Element<'a, Message> {
    let edit = editor.can_edit;
    let heading = column![
        container(
            text(title(&editor.name))
                .size(TITLE_SIZE)
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
        )
        .padding(Padding {
            bottom: TITLE_MARGIN,
            ..Padding::ZERO
        })
        .clip(true),
        text(CONFIGURE)
            .size(SUBTLE_SIZE)
            .style(palette::text::muted),
    ]
    .spacing(HEADER_GAP)
    .width(Fill);
    let delete = (!editor.is_everyone).then(|| delete_button(editor.can_delete));
    let header = row![heading]
        .push(delete)
        .spacing(SECTION_ROW_GAP)
        .align_y(Center);

    let display_subtitle = subtitle(DISPLAY);

    let color: Element<'a, Message> = color_field::view(editor.color, Message::Color)
        .label(ROLE_COLOR)
        .disabled(!edit)
        .into();
    let display = if editor.is_everyone {
        row![container(color).width(COLOR_WIDTH)]
    } else {
        let name = synced("", &editor.name)
            .on_input_maybe(edit.then_some(Message::Name as fn(String) -> Message));
        row![
            container(field(ROLE_NAME, name, None)).width(Fill),
            container(color).width(COLOR_WIDTH),
        ]
        .spacing(DISPLAY_GAP)
    };

    let mut page = Column::new()
        .spacing(GAP)
        .width(Fill)
        .push(header)
        .push(display_subtitle)
        .push(display);
    if !editor.is_everyone {
        page = page.push(
            container(
                column![
                    switch(
                        SHOW_SEPARATELY,
                        SHOW_SEPARATELY_DESCRIPTION.to_owned(),
                        editor.hoist,
                        edit.then_some(Message::Hoist as fn(bool) -> Message),
                    ),
                    switch(
                        ALLOW_MENTIONS,
                        allow_mentions_description(),
                        editor.mentionable,
                        edit.then_some(Message::Mentionable as fn(bool) -> Message),
                    ),
                    switch(
                        "Allow members to choose this role",
                        "Members can add or remove this role from their own profile when self-assignable roles are enabled.".to_owned(),
                        editor.self_assignable,
                        editor
                            .can_edit_self_assignable
                            .then_some(Message::ToggleSelfAssignable as fn(bool) -> Message),
                    ),
                ]
                .spacing(SWITCHES_GAP),
            )
            .padding(Padding {
                top: SWITCHES_GAP,
                bottom: SWITCHES_GAP,
                ..Padding::ZERO
            }),
        );
    }
    if editor.can_edit_self_assignable_sections {
        page = page.push(self_assignable_sections(editor));
    }
    page = page
        .push(clear_row(edit))
        .push(subtitle(PERMISSIONS))
        .push(permission_list::search(
            SEARCH_PERMISSIONS,
            &editor.search,
            Message::SearchPermissions,
        ))
        .push(permissions(editor));
    container(page)
        .padding(Padding {
            top: PADDING_TOP,
            bottom: PADDING_BOTTOM,
            ..Padding::ZERO
        })
        .into()
}

/// Advanced section fields use the same complete replacement request staged by the role
/// editor. Ordering is the vector order; all mutations remain behind the existing Save bar.
fn self_assignable_sections<'a>(editor: &RoleEditorModel) -> Element<'a, Message> {
    let mut body = Column::new().spacing(SWITCHES_GAP).width(Fill);
    body = body.push(subtitle("Member-selectable role sections"));
    let mut sections = editor.self_assignable_sections.clone();
    let role_is_assigned = editor.self_assignable_sections.iter().any(|section| {
        section.roles.iter().any(|choice| choice.id == editor.role_id)
    });
    let add = editor.self_assignable_sections.len() < 10
        && editor.can_edit_self_assignable
        && !role_is_assigned;
    let add_button = button(text("Add section").size(BUTTON_LABEL_SIZE))
        .height(SMALL_HEIGHT)
        .padding([0, 10])
        .on_press_maybe(add.then(|| {
            sections.push(fluxer_proto::models::SelfAssignableRoleSectionUpdate {
                id: None,
                content: String::new(),
                roles: vec![fluxer_proto::models::SelfAssignableRoleUpdate {
                    id: editor.role_id,
                    description: String::new(),
                }],
                max_roles: None,
                required_role_ids: Vec::new(),
            });
            Message::SelfAssignableSections(sections.clone())
        }))
        .style(palette::button::secondary);
    body = body.push(add_button);
    for index in 0..editor.self_assignable_sections.len() {
        let section = &editor.self_assignable_sections[index];
        let title = text(format!("Section {}", index + 1)).font(FONT_SANS_SEMIBOLD);
        let mut controls = row![title].spacing(HEADER_GAP).align_y(Center);
        if index > 0 {
            let mut moved = editor.self_assignable_sections.clone();
            moved.swap(index, index - 1);
            controls = controls.push(button(text("Move up").size(BUTTON_LABEL_SIZE))
                .on_press(Message::SelfAssignableSections(moved))
                .style(palette::button::secondary));
        }
        if index + 1 < editor.self_assignable_sections.len() {
            let mut moved = editor.self_assignable_sections.clone();
            moved.swap(index, index + 1);
            controls = controls.push(button(text("Move down").size(BUTTON_LABEL_SIZE))
                .on_press(Message::SelfAssignableSections(moved))
                .style(palette::button::secondary));
        }
        let mut removed = editor.self_assignable_sections.clone();
        removed.remove(index);
        controls = controls.push(button(text("Remove").size(BUTTON_LABEL_SIZE))
            .on_press(Message::SelfAssignableSections(removed))
            .style(palette::button::secondary));
        let content = synced("", &section.content).on_input({
            let sections = editor.self_assignable_sections.clone();
            move |value| {
                let mut updated = sections.clone();
                updated[index].content = value.chars().take(1000).collect();
                Message::SelfAssignableSections(updated)
            }
        });
        let limit = match section.max_roles {
            None => "No selection limit".to_owned(),
            Some(1) => "Choose one role".to_owned(),
            Some(n) => format!("Choose up to {n} roles"),
        };
        let max = section.roles.len().saturating_sub(1).max(1).min(25) as u32;
        let next_limit = match section.max_roles {
            None => Some(1),
            Some(1) if max > 1 => Some(2),
            Some(n) if n < max => Some(n + 1),
            _ => None,
        };
        let mut updated = editor.self_assignable_sections.clone();
        updated[index].max_roles = next_limit;
        let limit_button = button(text(limit).size(BUTTON_LABEL_SIZE))
            .on_press(Message::SelfAssignableSections(updated))
            .style(palette::button::secondary);
        let mut section_view = Column::new().spacing(HEADER_GAP)
            .push(controls)
            .push(field("Section text", content, None))
            .push(limit_button);
        for (id, name) in &editor.section_role_options {
            let selected = section.required_role_ids.contains(id);
            let mut required = editor.self_assignable_sections.clone();
            if selected {
                required[index].required_role_ids.retain(|role| role != id);
            } else if required[index].required_role_ids.len() < 25 {
                required[index].required_role_ids.push(*id);
            }
            section_view = section_view.push(toggler(selected)
                .label(format!("Visible to members with {name}"))
                .on_toggle_maybe((selected || section.required_role_ids.len() < 25)
                    .then_some(move |_| Message::SelfAssignableSections(required.clone()))));
        }
        body = body.push(container(section_view).padding(10));
    }
    body.into()
}

/// A `.sectionSubtitle`: uppercase, `--text-tertiary`, `margin: 1rem 0 0.625rem`.
fn subtitle<'a>(label: &str) -> Element<'a, Message> {
    container(
        text(label.to_uppercase())
            .size(SUBTITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        top: SUBTITLE_MARGIN_TOP,
        bottom: SUBTITLE_MARGIN_BOTTOM,
        ..Padding::ZERO
    })
    .into()
}

/// `.permHeaderRow`: the help text (`.permHelp`, `--text-primary-muted`) and "Clear
/// permissions" (`Button small` secondary), disabled for a role the user may not edit.
fn clear_row<'a>(enabled: bool) -> Element<'a, Message> {
    let help = text(CLEAR_HELP)
        .size(SUBTLE_SIZE)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .width(Fill);
    let button = button(
        container(
            text(CLEAR_PERMISSIONS)
                .size(BUTTON_LABEL_SIZE)
                .line_height(Pixels(18.0))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
        )
        .center_y(Fill),
    )
    .height(SMALL_HEIGHT)
    .padding([0, 10])
    .on_press_maybe(enabled.then_some(Message::ClearPermissions))
    .style(palette::button::secondary);
    row![help, button]
        .spacing(SECTION_ROW_GAP)
        .align_y(Center)
        .into()
}

/// The store's permission groups (`PermissionRoleCategory`), or "No permissions found"
/// when the search matched nothing.
fn permissions<'a>(editor: &RoleEditorModel) -> Element<'a, Message> {
    if editor.groups.is_empty() {
        return if editor.search.is_empty() {
            space().height(0).into()
        } else {
            permission_list::empty()
        };
    }
    let groups = editor
        .groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let rows = group
                .rows
                .iter()
                .map(|row| {
                    let permission = row.permission;
                    // A role the user may not edit has every switch disabled
                    // (`disabled={selectedRoleLocked || !canManageRoles}`), with the store's
                    // reason where it gives one.
                    let disabled = match row.disabled_text() {
                        Some(reason) => Some(reason),
                        None if !editor.can_edit => Some(""),
                        None => None,
                    };
                    permission_list::row(
                        row.title,
                        row.description,
                        Control::Switch(row.on),
                        disabled,
                        move |_| Message::TogglePermission(permission),
                    )
                })
                .collect();
            permission_list::group(Editor::Role, group.title, index == 0, rows)
        })
        .collect();
    permission_list::groups(groups)
}

/// "Delete role": `Button small` secondary with its `TrashIcon`; disabled for a role the user
/// may not delete.
fn delete_button<'a>(enabled: bool) -> Element<'a, Message> {
    let content = row![
        svg(icons::svg(IconName::Trash))
            .width(TRASH_ICON)
            .height(TRASH_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(DELETE_ROLE)
            .size(BUTTON_LABEL_SIZE)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
    ]
    .spacing(6)
    .align_y(Center);
    button(container(content).center_y(Fill))
        .height(SMALL_HEIGHT)
        .padding([0, 10])
        .on_press_maybe(enabled.then_some(Message::Delete))
        .style(palette::button::secondary)
        .into()
}

/// The form `Switch`: its label and helper text on the left, the switch on the right;
/// disabled without `on_toggle`.
fn switch<'a>(
    label: &str,
    description: String,
    value: bool,
    on_toggle: Option<fn(bool) -> Message>,
) -> Element<'a, Message> {
    let words = column![
        text(label.to_owned())
            .size(form::BODY_SIZE)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM),
        text(description)
            .size(13)
            .line_height(Pixels(20.0))
            .style(palette::text::muted),
    ]
    .spacing(4)
    .width(Fill);
    row![
        words,
        toggler(value)
            .size(20)
            .on_toggle_maybe(on_toggle)
            .style(palette::toggler::form)
    ]
    .spacing(16)
    .align_y(Center)
    .into()
}
