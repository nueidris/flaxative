//! Explicit entry point from Inbox. Keep the standard tabs usable on older instances.
pub(crate) mod archive;

use super::Message;
use crate::{
    Element,
    screens::main::search::results::{CardCtx, message_preview},
    widgets::button::{primary, secondary},
};
use flaxative_core::{
    EffectId,
    chat::favorites::{Action, copy, label, visible},
};
use iced::{
    Center, Fill,
    widget::{Column, column, container, row, scrollable, text, text_input},
};

/// A longer copy of a message scrolls in its own box.
const SNAPSHOT_MAX_HEIGHT: f32 = 240.0;

fn is_link_list_file(name: &str, content_type: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".txt")
        || content_type.eq_ignore_ascii_case("text/plain")
}

fn decode_link_list(bytes: &[u8]) -> Option<String> {
    if bytes.len() > flaxative_core::chat::favorites::MAX_LINK_INPUT_BYTES {
        return None;
    }
    std::str::from_utf8(bytes).ok().map(|text| text.to_owned())
}

pub(super) fn command(action: Action) -> Message {
    Message::Favorites(Box::new(action))
}

pub(super) fn view<'a>(ctx: CardCtx<'_>, view: EffectId) -> Element<'a, Message> {
    let library = &ctx.app.chat.inbox.favorites;
    let mut panel = column![text("Favorites").size(18)]
        .spacing(8)
        .padding(12)
        .width(Fill);
    if !library.notice.is_empty() {
        panel = panel.push(text(library.notice.clone()).size(14));
    }
    if let Some((ticket, review)) = library.archive_selection() {
        return panel
            .push(archive::view(view, ticket, review))
            .height(Fill)
            .into();
    }
    if let Some(files) = &library.archive_outcomes {
        panel = panel.push(
            text(format!(
                "{}/{} processed · {} added · {} failed to add · {} skipped",
                library.archive_processed(),
                library.total,
                library.saved,
                library.failed,
                library.skipped
            ))
            .size(13),
        );
        panel = panel.push(
            text(format!(
                "{} files restored · {} unchanged · {} failed to restore · {} favorites no longer available",
                files.restored, files.unchanged, files.restore_failed, files.removed
            ))
            .size(13),
        );
    } else if library.total > 0 || library.skipped > 0 {
        panel = panel.push(
            text(format!(
                "{} accepted · {} failed · {} skipped · {} queued",
                library.saved,
                library.failed,
                library.skipped,
                library.staged()
            ))
            .size(13),
        );
    }
    if library.busy() {
        if let Some(ticket) = library.archive_progress() {
            panel = panel.push(
                secondary("Stop archive import")
                    .on_press(command(Action::CancelArchive(ticket.clone()))),
            );
        } else if library.importing() {
            panel = panel.push(
                secondary("Stop after this item")
                    .on_press_maybe((library.staged() > 0).then(|| command(Action::Cancel))),
            );
        } else {
            panel = panel.push(text("Loading…"));
        }
    } else if !library.ready {
        panel = panel.push(secondary("Check again").on_press(command(Action::Open)));
    } else if let Some(edit) = &library.editor {
        if edit.confirming {
            panel = panel.push(text("Remove this item from Favorites?")).push(
                row![
                    secondary("Cancel").on_press(command(Action::Back)),
                    primary("Remove").on_press(command(Action::Remove))
                ]
                .spacing(8),
            );
        } else {
            panel = panel
                .push(text_input("Name", &edit.name).on_input(|s| command(Action::Name(s))))
                .push(
                    row![
                        text_input("New tag", &edit.tag)
                            .on_input(|s| command(Action::Tag(s)))
                            .on_submit(command(Action::AddTag)),
                        secondary("Add tag").on_press(command(Action::AddTag))
                    ]
                    .spacing(6),
                );
            let mut controls = row![
                primary("Save").on_press(command(Action::Save)),
                secondary("Back").on_press(command(Action::Back))
            ]
            .spacing(6);
            if !library.messages {
                controls =
                    controls.push(secondary("Remove…").on_press(command(Action::ConfirmRemove)));
            }
            panel = panel.push(controls);
            let mut tags = Column::new().spacing(4);
            for (index, tag) in edit.tags.iter().enumerate() {
                tags = tags.push(
                    row![
                        text(tag.clone()).width(Fill),
                        secondary("Remove tag").on_press(command(Action::RemoveTag(index)))
                    ]
                    .align_y(Center),
                );
            }
            panel = panel.push(scrollable(tags).height(Fill));
        }
    } else if library.staged() > 0 {
        panel = panel.push(
            row![
                primary("Import").on_press(command(Action::Import)),
                secondary("Cancel").on_press(command(Action::Cancel))
            ]
            .spacing(8),
        );
        let mut preview = Column::new().spacing(6);
        for item in library.preview() {
            preview = preview.push(text(item.to_owned()).size(14));
        }
        panel = panel.push(scrollable(preview).height(Fill));
    } else {
        panel = panel.push(
            row![
                secondary(if library.messages {
                    "Media & links"
                } else {
                    "Refresh media"
                })
                .on_press(command(Action::List(false))),
                secondary(if library.messages {
                    "Refresh messages"
                } else {
                    "Messages"
                })
                .on_press(command(Action::List(true)))
            ]
            .spacing(6),
        );
        if !library.messages {
            panel=panel.push(row![primary("Paste links").on_press(Message::PasteFavorites(view)),secondary("Choose files").on_press(Message::PickFavorites(view))].spacing(6))
                .push(text("Paste up to 100 links, choose one .txt link list (64 KiB max), or choose up to 20 media files (25 MiB total). Review before import.").size(12));
            if let Some(actor) = super::super::FavoriteActor::of(ctx.app) {
                panel = panel.push(
                    secondary("Review Favorites ZIP (25 MiB max)")
                        .on_press(Message::PickArchive(view, actor)),
                );
            }
        }
        let placeholder = if library.unsearchable {
            "Filter loaded names and tags"
        } else if library.messages {
            "Search bookmarks"
        } else {
            "Search favorites"
        };
        let mut search = row![
            text_input(placeholder, &library.filter)
                .on_input(|value| command(Action::Filter(value)))
                .on_submit(command(Action::Search))
        ]
        .align_y(Center)
        .spacing(6);
        if library.can_search() && library.found.is_none() {
            search = search.push(secondary("Search all").on_press(command(Action::Search)));
        }
        panel = panel.push(search);
        if let Some(scanned) = library.found.as_ref().and_then(|found| found.partial) {
            panel = panel.push(
                text(if library.messages {
                    "Only your newest bookmarks were searched.".to_owned()
                } else {
                    format!("Showing results from your newest {scanned} favorites")
                })
                .size(12),
            );
        }
        let items = library.shown();
        let mut list = Column::new().spacing(10).width(Fill);
        if items.is_empty() {
            list = list.push(text(if library.found.is_some() {
                "No results. Try another word."
            } else if library.query().is_empty() {
                "No items to show."
            } else {
                "No match in loaded items."
            }));
        }
        for item in items {
            if !visible(item) {
                list = list.push(text("Unavailable item"));
                continue;
            }
            let mut info = column![text(label(item).to_owned()).size(15)].width(Fill);
            if !item.tags.is_empty() {
                let mut summary = item
                    .tags
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" · ");
                if item.tags.len() > 4 {
                    summary.push_str(" …");
                }
                info = info.push(text(summary).size(12));
            }
            if item.status.as_deref() == Some("resolving") {
                info = info.push(text("Processing").size(12));
            }
            let mut line = row![info].align_y(Center).spacing(4);
            if item.kind == "link" && item.status.as_deref() == Some("ready") && item.url.is_some()
            {
                line = line.push(secondary("Open").on_press(Message::OpenFavorite(item.id)));
            }
            if let Some(source) = item.source {
                line = line.push(secondary("Jump").on_press(Message::Jump {
                    channel_id: source.channel_id,
                    message_id: source.message_id,
                }));
            }
            list = list.push(line.push(secondary("Edit").on_press(command(Action::Edit(item.id)))));
            if let Some(message) = copy(ctx.app, item) {
                let (channel_id, message_id) = (message.channel_id, message.id);
                let copy = message_preview(message, ctx, move |event| Message::Row {
                    channel_id,
                    message_id,
                    event,
                });
                // A clipped container would still take clicks below its edge.
                list = list
                    .push(container(scrollable(copy).width(Fill)).max_height(SNAPSHOT_MAX_HEIGHT));
            }
        }
        if library.more() {
            list = list.push(secondary("Load more").on_press(command(Action::More)));
        }
        panel = panel.push(scrollable(list).height(Fill));
    }
    panel.height(Fill).into()
}

/// A picker result can only stage the selection in the view that requested it.
/// The outer task is also scoped to the account in app.rs.
pub(crate) fn pick(
    view: EffectId,
    dialogs: Option<&dyn crate::files::Dialogs>,
    reader: std::sync::Arc<dyn crate::files::SoundFileReader>,
    limit: u64,
) -> iced::Task<Message> {
    use flaxative_core::chat::favorites::{FILE_BUDGET, MAX_FILES, Source, media_type};
    let Some(dialogs) = dialogs else {
        return iced::Task::done(command(Action::PickerUnavailable(view)));
    };
    let pick = dialogs.pick_files(true);
    iced::Task::perform(
        async move {
            let selected = pick.await;
            let total = selected.len();
            if selected.iter().any(archive::is_zip) {
                return Action::InvalidArchiveSelection(view);
            }
            if total != 1 && selected.iter().any(|file| is_link_list_file(&file.name, &file.content_type)) {
                return Action::InvalidLinkFile(view);
            }
            if total == 1 {
                let file = &selected[0];
                if is_link_list_file(&file.name, &file.content_type) {
                    if file.size > flaxative_core::chat::favorites::MAX_LINK_INPUT_BYTES as u64 {
                        return Action::InvalidLinkFile(view);
                    }
                    return match reader
                        .read(
                            file.path.clone(),
                            flaxative_core::chat::favorites::MAX_LINK_INPUT_BYTES,
                        )
                        .await
                    {
                        Ok(bytes) => decode_link_list(bytes.as_ref()).map_or(
                            Action::InvalidLinkFile(view),
                            |text| Action::Links(view, text),
                        ),
                        Err(_) => Action::InvalidLinkFile(view),
                    };
                }
            }
            let mut remaining = FILE_BUDGET;
            let mut files = Vec::new();
            for file in selected.into_iter().take(MAX_FILES) {
                let max = remaining.min(usize::try_from(limit).unwrap_or(usize::MAX));
                if file.size == 0 || file.size > max as u64 || !media_type(&file.content_type) {
                    continue;
                }
                if let Ok(bytes) = reader.read(file.path, max).await
                    && !bytes.is_empty()
                    && bytes.len() <= max
                {
                    remaining -= bytes.len();
                    files.push(Source::File {
                        name: file.name,
                        mime: file.content_type,
                        bytes,
                    });
                }
            }
            let rejected = total - files.len();
            Action::Files(view, files, rejected)
        },
        command,
    )
}

#[cfg(test)]
mod link_list_file_tests {
    use super::{decode_link_list, is_link_list_file};
    use flaxative_core::chat::favorites::MAX_LINK_INPUT_BYTES;

    #[test]
    fn accepts_txt_or_plain_text_and_requires_bounded_utf8() {
        assert!(is_link_list_file("links.TXT", "application/octet-stream"));
        assert!(is_link_list_file("links", "text/plain"));
        assert!(!is_link_list_file("links.zip", "application/zip"));
        assert_eq!(
            decode_link_list(b"https://example.test"),
            Some("https://example.test".into())
        );
        assert_eq!(decode_link_list(&[0xff]), None);
        assert_eq!(decode_link_list(&vec![b'a'; MAX_LINK_INPUT_BYTES + 1]), None);
    }
}
