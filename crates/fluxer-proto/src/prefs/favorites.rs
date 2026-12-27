//! Account-synced Favorite channels (`SyncedPreferences.favorites = 40` in
//! Fluxer's `user/preferences/v1/preferences.proto`). This is separate from saved-message
//! bookmarks and soundboard/GIF favorites.

use super::PrefsError;
use super::pickers::{Message, UnknownFields};
use super::wire::{self, Field, WireValue, put_len_field, put_string_field, put_varint_field};

/// One channel shortcut in the Favorites sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FavoriteChannel {
    pub channel_id: String,
    pub guild_id: String,
    pub parent_id: Option<String>,
    pub position: i32,
    pub nickname: Option<String>,
    /// Future wire fields, preserved on edits.
    pub unknown: UnknownFields,
}

impl Message for FavoriteChannel {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Len(value)) => self.channel_id = text(value),
            (2, WireValue::Len(value)) => self.guild_id = text(value),
            (3, WireValue::Len(value)) => self.parent_id = Some(text(value)),
            (4, WireValue::Varint(value)) => self.position = from_wire(value),
            (5, WireValue::Len(value)) => self.nickname = Some(text(value)),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        put_string_field(out, 1, &self.channel_id);
        put_string_field(out, 2, &self.guild_id);
        if let Some(parent_id) = &self.parent_id {
            put_len_field(out, 3, parent_id.as_bytes());
        }
        put_varint_field(out, 4, to_wire(self.position));
        if let Some(nickname) = &self.nickname {
            put_len_field(out, 5, nickname.as_bytes());
        }
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

/// A user-created category for their Favorite channels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FavoriteCategory {
    pub id: String,
    pub name: String,
    pub position: i32,
    /// Future wire fields, preserved on edits.
    pub unknown: UnknownFields,
}

/// A category-level operation. Updates name or position on the category currently in the
/// latest preferences snapshot; deleting a category keeps its channels as ungrouped favorites.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FavoriteCategoryEdit {
    Rename {
        category_id: String,
        name: String,
    },
    Upsert {
        category_id: String,
        name: Option<String>,
        position: Option<i32>,
    },
    Delete {
        category_id: String,
    },
    /// Move one category before another stable category ID, or to the end when `None`.
    Move {
        category_id: String,
        before_category_id: Option<String>,
    },
}

/// Whether one stable category ID belongs in `collapsed_category_ids`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FavoriteCategoryCollapse {
    pub category_id: String,
    pub collapsed: bool,
}

/// Moves an existing favorite shortcut into or out of a category without replacing the
/// account's other favorite channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FavoriteChannelCategoryEdit {
    pub channel_id: String,
    pub guild_id: String,
    pub category_id: Option<String>,
}

/// Reorders one favorite channel in the global position list and optionally changes its
/// category. `before_channel_id` is a stable neighbor anchor; `None` appends to the
/// destination category. The settings queue replays this operation against its newest
/// snapshot after a synced-preferences conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FavoriteChannelReorderEdit {
    pub channel_id: String,
    pub guild_id: String,
    pub category_id: Option<String>,
    pub before_channel_id: Option<String>,
}

impl Message for FavoriteCategory {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Len(value)) => self.id = text(value),
            (2, WireValue::Len(value)) => self.name = text(value),
            (3, WireValue::Varint(value)) => self.position = from_wire(value),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        put_string_field(out, 1, &self.id);
        put_string_field(out, 2, &self.name);
        put_varint_field(out, 3, to_wire(self.position));
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

/// Account-scoped Favorites sidebar data from Fluxer's synced user preferences.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FavoritesState {
    pub channels: Vec<FavoriteChannel>,
    pub categories: Vec<FavoriteCategory>,
    pub collapsed_category_ids: Vec<String>,
    pub hide_muted_channels: bool,
    pub muted: bool,
    /// Future wire fields, preserved on edits.
    pub unknown: UnknownFields,
}

/// A desired shortcut membership change, rebased onto the newest server snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FavoriteChannelEdit {
    pub channel_id: String,
    pub guild_id: String,
    pub favorite: bool,
}

impl FavoritesState {
    /// Add/remove only the named channel, preserving categories, labels, positions and unknown fields.
    pub fn apply_channel(&mut self, edit: &FavoriteChannelEdit) -> bool {
        let exists = self
            .channels
            .iter()
            .any(|entry| entry.channel_id == edit.channel_id && entry.guild_id == edit.guild_id);
        if exists == edit.favorite {
            return false;
        }
        if edit.favorite {
            let position = self
                .channels
                .iter()
                .filter(|entry| entry.parent_id.is_none())
                .map(|entry| entry.position)
                .chain(self.categories.iter().map(|category| category.position))
                .max()
                .map_or(0, |position| position.saturating_add(1));
            self.channels.push(FavoriteChannel {
                channel_id: edit.channel_id.clone(),
                guild_id: edit.guild_id.clone(),
                position,
                ..FavoriteChannel::default()
            });
        } else {
            self.channels.retain(|entry| {
                entry.channel_id != edit.channel_id || entry.guild_id != edit.guild_id
            });
        }
        true
    }
}

impl FavoritesState {
    /// Applies an operation by stable category ID, mutating only known fields so unknown
    /// fields on the latest category record survive. A delete unassigns its channels.
    pub fn apply_category(&mut self, edit: &FavoriteCategoryEdit) -> bool {
        match edit {
            FavoriteCategoryEdit::Rename { category_id, name } => {
                if name.trim().is_empty() || name.chars().count() > 100 {
                    return false;
                }
                let Some(category) = self
                    .categories
                    .iter_mut()
                    .find(|category| category.id == *category_id)
                else {
                    return false;
                };
                if category.name == *name {
                    return false;
                }
                category.name.clone_from(name);
                true
            }
            FavoriteCategoryEdit::Upsert {
                category_id,
                name,
                position,
            } => {
                if category_id.is_empty()
                    || name
                        .as_ref()
                        .is_some_and(|name| name.trim().is_empty() || name.chars().count() > 100)
                {
                    return false;
                }
                if let Some(category) = self
                    .categories
                    .iter_mut()
                    .find(|item| item.id == *category_id)
                {
                    let before = category.clone();
                    if let Some(name) = name {
                        category.name.clone_from(name);
                    }
                    if let Some(position) = position {
                        category.position = *position;
                    }
                    *category != before
                } else if let Some(name) = name {
                    self.categories.push(FavoriteCategory {
                        id: category_id.clone(),
                        name: name.clone(),
                        position: position.unwrap_or_else(|| {
                            self.categories
                                .iter()
                                .map(|category| category.position)
                                .max()
                                .unwrap_or(-1)
                                .saturating_add(1)
                        }),
                        ..FavoriteCategory::default()
                    });
                    true
                } else {
                    false
                }
            }
            FavoriteCategoryEdit::Delete { category_id } => {
                let before = self.categories.len();
                self.categories
                    .retain(|category| category.id != *category_id);
                if self.categories.len() == before {
                    return false;
                }
                for channel in &mut self.channels {
                    if channel.parent_id.as_deref() == Some(category_id.as_str()) {
                        channel.parent_id = None;
                    }
                }
                self.collapsed_category_ids.retain(|id| id != category_id);
                true
            }
            FavoriteCategoryEdit::Move {
                category_id,
                before_category_id,
            } => self.move_category_before(category_id, before_category_id.as_deref()),
        }
    }

    /// Applies one category drag by stable neighbor ID, then rewrites positions contiguously
    /// as the canonical Favorites store does. Missing/stale IDs are ignored.
    pub fn move_category_before(&mut self, category_id: &str, before_id: Option<&str>) -> bool {
        if category_id.is_empty()
            || before_id == Some(category_id)
            || !self.categories.iter().any(|category| category.id == category_id)
            || before_id.is_some_and(|id| {
                !self.categories.iter().any(|category| category.id == id)
            })
            || i32::try_from(self.categories.len()).is_err()
        {
            return false;
        }
        let mut ordered = self.categories.clone();
        ordered.sort_by_key(|category| category.position);
        let Some(from) = ordered.iter().position(|category| category.id == category_id) else {
            return false;
        };
        let moved = ordered.remove(from);
        let to = before_id
            .and_then(|id| ordered.iter().position(|category| category.id == id))
            .unwrap_or(ordered.len());
        ordered.insert(to, moved);
        let changed = ordered != self.categories;
        if !changed {
            return false;
        }
        for (position, category) in ordered.iter_mut().enumerate() {
            category.position = i32::try_from(position).expect("category count checked");
        }
        self.categories = ordered;
        true
    }

    /// Applies a collapse toggle only to a category present in the rebased snapshot.
    pub fn apply_category_collapse(&mut self, edit: &FavoriteCategoryCollapse) -> bool {
        if !self
            .categories
            .iter()
            .any(|category| category.id == edit.category_id)
        {
            return false;
        }
        let was_collapsed = self
            .collapsed_category_ids
            .iter()
            .any(|id| id == &edit.category_id);
        if edit.collapsed == was_collapsed {
            return false;
        }
        if edit.collapsed {
            self.collapsed_category_ids.push(edit.category_id.clone());
        } else {
            self.collapsed_category_ids
                .retain(|id| id != &edit.category_id);
        }
        true
    }

    /// Applies a move to a favorite shortcut present in the latest snapshot. Unknown or
    /// removed shortcuts and stale category IDs are ignored.
    pub fn apply_channel_category(&mut self, edit: &FavoriteChannelCategoryEdit) -> bool {
        if edit
            .category_id
            .as_ref()
            .is_some_and(|id| !self.categories.iter().any(|category| &category.id == id))
        {
            return false;
        }
        let Some(channel) = self
            .channels
            .iter_mut()
            .find(|item| item.channel_id == edit.channel_id && item.guild_id == edit.guild_id)
        else {
            return false;
        };
        if channel.parent_id == edit.category_id {
            return false;
        }
        channel.parent_id.clone_from(&edit.category_id);
        true
    }

    /// Applies one channel drag against the latest favorites snapshot. Channels keep their
    /// global position ordering; grouped and ungrouped channels share that list just as they
    /// do in the canonical Favorites store. Unknown fields stay on the channel records.
    pub fn reorder_channel(&mut self, edit: &FavoriteChannelReorderEdit) -> bool {
        if edit
            .category_id
            .as_ref()
            .is_some_and(|id| !self.categories.iter().any(|category| &category.id == id))
            || i32::try_from(self.channels.len()).is_err()
        {
            return false;
        }
        let Some(current) = self.channels.iter().find(|channel| {
            channel.channel_id == edit.channel_id && channel.guild_id == edit.guild_id
        }) else {
            return false;
        };
        if edit.before_channel_id.as_deref() == Some(current.channel_id.as_str()) {
            return false;
        }
        if let Some(before_id) = &edit.before_channel_id {
            let Some(before) = self
                .channels
                .iter()
                .find(|channel| channel.channel_id == *before_id)
            else {
                return false;
            };
            if before.parent_id.as_deref() != edit.category_id.as_deref() {
                return false;
            }
        }

        let mut ordered = self.channels.clone();
        ordered.sort_by_key(|channel| channel.position);
        let Some(from) = ordered.iter().position(|channel| {
            channel.channel_id == edit.channel_id && channel.guild_id == edit.guild_id
        }) else {
            return false;
        };
        let mut moved = ordered.remove(from);
        moved.parent_id.clone_from(&edit.category_id);
        let to = if let Some(before_id) = &edit.before_channel_id {
            let Some(index) = ordered
                .iter()
                .position(|channel| channel.channel_id == *before_id)
            else {
                return false;
            };
            index
        } else {
            ordered
                .iter()
                .rposition(|channel| channel.parent_id == edit.category_id)
                .map_or(ordered.len(), |index| index + 1)
        };
        ordered.insert(to, moved);
        if ordered == self.channels {
            return false;
        }
        for (position, channel) in ordered.iter_mut().enumerate() {
            channel.position = i32::try_from(position).expect("channel count checked");
        }
        self.channels = ordered;
        true
    }
}

impl Message for FavoritesState {
    fn merge(&mut self, field: &Field<'_>) -> Result<bool, PrefsError> {
        match (field.number, field.value) {
            (1, WireValue::Len(value)) => self.channels.push(FavoriteChannel::decode(value)?),
            (2, WireValue::Len(value)) => self.categories.push(FavoriteCategory::decode(value)?),
            (3, WireValue::Len(value)) => self.collapsed_category_ids.push(text(value)),
            (4, WireValue::Varint(value)) => self.hide_muted_channels = value != 0,
            (5, WireValue::Varint(value)) => self.muted = value != 0,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn write_known(&self, out: &mut Vec<u8>) {
        for channel in &self.channels {
            put_len_field(out, 1, &channel.encode());
        }
        for category in &self.categories {
            put_len_field(out, 2, &category.encode());
        }
        for id in &self.collapsed_category_ids {
            put_string_field(out, 3, id);
        }
        put_varint_field(out, 4, u64::from(self.hide_muted_channels));
        put_varint_field(out, 5, u64::from(self.muted));
    }

    fn unknown(&self) -> &UnknownFields {
        &self.unknown
    }

    fn unknown_mut(&mut self) -> &mut UnknownFields {
        &mut self.unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_edits_use_stable_ids_and_keep_unrelated_favorites() {
        let mut state = FavoritesState {
            categories: vec![FavoriteCategory {
                id: "work".into(),
                name: "Old name".into(),
                position: 3,
                ..FavoriteCategory::default()
            }],
            channels: vec![
                FavoriteChannel {
                    channel_id: "one".into(),
                    guild_id: "guild".into(),
                    parent_id: Some("work".into()),
                    ..FavoriteChannel::default()
                },
                FavoriteChannel {
                    channel_id: "two".into(),
                    guild_id: "other".into(),
                    parent_id: None,
                    ..FavoriteChannel::default()
                },
            ],
            collapsed_category_ids: vec!["work".into()],
            ..FavoritesState::default()
        };
        assert!(state.apply_category(&FavoriteCategoryEdit::Upsert {
            category_id: "work".into(),
            name: Some("Renamed".into()),
            position: None,
        }));
        assert_eq!(state.categories[0].name, "Renamed");
        assert_eq!(state.categories[0].position, 3);
        assert!(!state.apply_category(&FavoriteCategoryEdit::Rename {
            category_id: "stale".into(),
            name: "Must not reappear".into(),
        }));
        assert_eq!(state.categories.len(), 1);
        assert!(state.apply_category(&FavoriteCategoryEdit::Delete {
            category_id: "work".into(),
        }));
        assert!(state.categories.is_empty());
        assert!(
            state
                .channels
                .iter()
                .all(|channel| channel.parent_id.is_none())
        );
        assert!(state.collapsed_category_ids.is_empty());
    }

    #[test]
    fn category_creation_uses_the_supplied_stable_id_and_next_position() {
        let mut state = FavoritesState {
            categories: vec![FavoriteCategory {
                id: "existing".into(),
                name: "Existing".into(),
                position: 8,
                ..FavoriteCategory::default()
            }],
            ..FavoritesState::default()
        };
        assert!(state.apply_category(&FavoriteCategoryEdit::Upsert {
            category_id: "new-id".into(),
            name: Some("New category".into()),
            position: None,
        }));
        let created = state
            .categories
            .iter()
            .find(|category| category.id == "new-id")
            .expect("created category");
        assert_eq!(created.position, 9);
        assert_eq!(created.name, "New category");
        assert_eq!(state.categories[0].id, "existing");
    }

    #[test]
    fn favorite_channel_move_requires_live_shortcut_and_category() {
        let mut state = FavoritesState {
            categories: vec![FavoriteCategory {
                id: "work".into(),
                name: "Work".into(),
                ..FavoriteCategory::default()
            }],
            channels: vec![FavoriteChannel {
                channel_id: "channel".into(),
                guild_id: "guild".into(),
                parent_id: None,
                ..FavoriteChannel::default()
            }],
            ..FavoritesState::default()
        };
        let edit = FavoriteChannelCategoryEdit {
            channel_id: "channel".into(),
            guild_id: "guild".into(),
            category_id: Some("work".into()),
        };
        assert!(state.apply_channel_category(&edit));
        assert_eq!(state.channels[0].parent_id.as_deref(), Some("work"));
        assert!(!state.apply_channel_category(&edit));
        assert!(!state.apply_channel_category(&FavoriteChannelCategoryEdit {
            channel_id: "channel".into(),
            guild_id: "wrong-guild".into(),
            category_id: None,
        }));
        assert!(!state.apply_channel_category(&FavoriteChannelCategoryEdit {
            channel_id: "missing".into(),
            guild_id: "guild".into(),
            category_id: None,
        }));
        assert!(!state.apply_channel_category(&FavoriteChannelCategoryEdit {
            channel_id: "channel".into(),
            guild_id: "guild".into(),
            category_id: Some("stale-category".into()),
        }));
        assert_eq!(state.channels[0].parent_id.as_deref(), Some("work"));
    }

    #[test]
    fn category_collapse_is_idempotent_and_does_not_create_orphans() {
        let mut state = FavoritesState {
            categories: vec![FavoriteCategory {
                id: "work".into(),
                name: "Work".into(),
                ..FavoriteCategory::default()
            }],
            ..FavoritesState::default()
        };
        let collapse = FavoriteCategoryCollapse {
            category_id: "work".into(),
            collapsed: true,
        };
        assert!(state.apply_category_collapse(&collapse));
        assert!(!state.apply_category_collapse(&collapse));
        assert!(!state.apply_category_collapse(&FavoriteCategoryCollapse {
            category_id: "stale".into(),
            collapsed: true,
        }));
        assert_eq!(state.collapsed_category_ids, ["work"]);
        assert!(state.apply_category_collapse(&FavoriteCategoryCollapse {
            category_id: "work".into(),
            collapsed: false,
        }));
        assert!(state.collapsed_category_ids.is_empty());
    }

    #[test]
    fn renaming_a_category_preserves_its_unknown_wire_fields() {
        // id="x", name="Old", position=3, plus unknown field 9 = 123.
        let category = FavoriteCategory::decode(&[
            0x0a, 0x01, b'x', 0x12, 0x03, b'O', b'l', b'd', 0x18, 0x03, 0x48, 0x7b,
        ])
        .expect("synthetic category");
        let mut state = FavoritesState {
            categories: vec![category.clone()],
            ..FavoritesState::default()
        };
        assert!(state.apply_category(&FavoriteCategoryEdit::Upsert {
            category_id: "x".into(),
            name: Some("New".into()),
            position: None,
        }));
        let category = state.categories.remove(0);
        let encoded = category.encode();
        assert!(encoded.windows(2).any(|field| field == [0x48, 0x7b]));
        let decoded = FavoriteCategory::decode(&encoded).expect("renamed category");
        assert_eq!(decoded.name, "New");
        assert_eq!(decoded.position, 3);
    }

    #[test]
    fn category_drag_reorders_stable_ids_and_keeps_unknown_fields() {
        let moved = FavoriteCategory::decode(&[
            0x0a, 0x01, b'c', 0x12, 0x01, b'C', 0x18, 0x02, 0x48, 0x7b,
        ])
        .expect("synthetic category with a future field");
        let mut state = FavoritesState {
            categories: vec![
                FavoriteCategory {
                    id: "a".into(),
                    name: "A".into(),
                    position: 0,
                    ..FavoriteCategory::default()
                },
                FavoriteCategory {
                    id: "b".into(),
                    name: "B".into(),
                    position: 1,
                    ..FavoriteCategory::default()
                },
                moved,
            ],
            ..FavoritesState::default()
        };
        assert!(state.apply_category(&FavoriteCategoryEdit::Move {
            category_id: "c".into(),
            before_category_id: Some("a".into()),
        }));
        assert_eq!(
            state
                .categories
                .iter()
                .map(|category| category.id.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "b"]
        );
        assert_eq!(
            state
                .categories
                .iter()
                .map(|category| category.position)
                .collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert!(
            state.categories[0]
                .encode()
                .windows(2)
                .any(|field| field == [0x48, 0x7b])
        );
        assert!(!state.move_category_before("c", Some("missing")));
    }

    #[test]
    fn channel_drag_rebases_by_neighbor_and_keeps_groups_and_unknown_fields() {
        let loose = FavoriteChannel::decode(&[
            0x0a, 0x05, b'l', b'o', b'o', b's', b'e', 0x12, 0x05, b'g', b'u', b'i', b'l', b'd',
            0x20, 0x02, 0x48, 0x7b,
        ])
        .expect("synthetic channel with a future field");
        let mut state = FavoritesState {
            categories: vec![
                FavoriteCategory {
                    id: "work".into(),
                    name: "Work".into(),
                    position: 0,
                    ..FavoriteCategory::default()
                },
                FavoriteCategory {
                    id: "other".into(),
                    name: "Other".into(),
                    position: 1,
                    ..FavoriteCategory::default()
                },
            ],
            channels: vec![
                FavoriteChannel {
                    channel_id: "first".into(),
                    guild_id: "guild".into(),
                    parent_id: Some("work".into()),
                    position: 0,
                    ..FavoriteChannel::default()
                },
                FavoriteChannel {
                    channel_id: "last".into(),
                    guild_id: "guild".into(),
                    parent_id: Some("work".into()),
                    position: 1,
                    ..FavoriteChannel::default()
                },
                loose,
                FavoriteChannel {
                    channel_id: "other-channel".into(),
                    guild_id: "elsewhere".into(),
                    parent_id: Some("other".into()),
                    position: 3,
                    ..FavoriteChannel::default()
                },
            ],
            ..FavoritesState::default()
        };
        assert!(state.reorder_channel(&FavoriteChannelReorderEdit {
            channel_id: "loose".into(),
            guild_id: "guild".into(),
            category_id: Some("work".into()),
            before_channel_id: Some("last".into()),
        }));
        assert_eq!(
            state
                .channels
                .iter()
                .map(|channel| channel.channel_id.as_str())
                .collect::<Vec<_>>(),
            ["first", "loose", "last", "other-channel"]
        );
        assert_eq!(state.channels[1].parent_id.as_deref(), Some("work"));
        assert!(
            state.channels[1]
                .encode()
                .windows(2)
                .any(|field| field == [0x48, 0x7b])
        );
        assert!(state.reorder_channel(&FavoriteChannelReorderEdit {
            channel_id: "first".into(),
            guild_id: "guild".into(),
            category_id: None,
            before_channel_id: None,
        }));
        assert_eq!(state.channels[3].channel_id, "first");
        assert_eq!(state.channels[3].parent_id, None);
        assert_eq!(
            state
                .channels
                .iter()
                .map(|channel| channel.position)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        let other = state.channels.iter().find(|channel| channel.channel_id == "other-channel").unwrap();
        assert_eq!(other.parent_id.as_deref(), Some("other"));
        assert!(!state.reorder_channel(&FavoriteChannelReorderEdit {
            channel_id: "loose".into(),
            guild_id: "guild".into(),
            category_id: Some("work".into()),
            before_channel_id: Some("stale".into()),
        }));
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "protobuf int32 uses two's-complement varints"
)]
fn from_wire(value: u64) -> i32 {
    value as i32
}

#[expect(
    clippy::cast_sign_loss,
    reason = "protobuf int32 uses two's-complement varints"
)]
fn to_wire(value: i32) -> u64 {
    value as u64
}
