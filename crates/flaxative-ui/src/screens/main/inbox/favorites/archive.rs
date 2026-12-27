//! A local archive stays out of the ordinary media-upload queue.
use super::{Message, command};
use crate::{
    Element,
    files::{Dialogs, FileFilter, PickedFile, SoundFileReader},
    widgets::button::{primary, secondary},
};
use flaxative_core::{
    EffectId,
    chat::favorites::{
        Action, ArchiveReview, ArchiveTicket, FILE_BUDGET,
        archive::{self, Review},
    },
};
use iced::{
    Fill, Task,
    widget::{Column, column, row, scrollable, text},
};
use std::sync::Arc;

const SELECT_ONE: &str = "Choose one Favorites ZIP by itself.";
const TOO_LARGE: &str = "Choose a ZIP up to 25 MiB with at most 500 favorites and 25 MiB unpacked.";
const FAILED: &str = "Could not read the Favorites archive.";
const PREVIEW: usize = 20;

pub(super) fn is_zip(file: &PickedFile) -> bool {
    file.name.to_ascii_lowercase().ends_with(".zip")
        || ["application/zip", "application/x-zip-compressed"]
            .iter()
            .any(|mime| file.content_type.eq_ignore_ascii_case(mime))
}

fn single(mut files: Vec<PickedFile>) -> Result<Option<PickedFile>, &'static str> {
    if files.is_empty() {
        return Ok(None);
    }
    let file = files.pop().ok_or(SELECT_ONE)?;
    if !files.is_empty() || !is_zip(&file) {
        return Err(SELECT_ONE);
    }
    if file.size > FILE_BUDGET as u64 {
        return Err(TOO_LARGE);
    }
    if file.size == 0 {
        return Err(FAILED);
    }
    Ok(Some(file))
}

async fn read(
    files: Vec<PickedFile>,
    reader: Arc<dyn SoundFileReader>,
) -> Result<Option<ArchiveReview>, &'static str> {
    let Some(file) = single(files)? else {
        return Ok(None);
    };
    let bytes = reader
        .read(file.path, FILE_BUDGET)
        .await
        .map_err(|error| match error {
            crate::files::FileError::TooLarge => TOO_LARGE,
            _ => FAILED,
        })?;
    if bytes.len() as u64 != file.size {
        return Err("The file changed. Choose it again.");
    }
    // Iced may poll the future outside a Tokio runtime.
    let (send, receive) = iced::futures::channel::oneshot::channel();
    std::thread::Builder::new()
        .name("favorites-zip".into())
        .spawn(move || {
            // Preserve the editor's local ceiling for review. Apply server limits before any future create.
            let result = archive::parse(bytes.as_ref(), flaxative_core::chat::favorites::MAX_TAGS);
            let _ = send.send(result);
        })
        .map_err(|_| FAILED)?;
    let review = receive
        .await
        .map_err(|_| FAILED)?
        .map_err(|error| match error {
            archive::Error::Limit => TOO_LARGE,
            archive::Error::Manifest => "Expected a Fluxer Favorites v1 archive.",
            archive::Error::Integrity => {
                "The archived bytes do not match the recorded size or checksum."
            }
            archive::Error::Zip => "Invalid, unsafe or unsupported Favorites ZIP.",
        })?;
    Ok(Some(ArchiveReview(Arc::new(review))))
}

pub(crate) fn pick(
    view: EffectId,
    ticket: ArchiveTicket,
    dialogs: Option<&dyn Dialogs>,
    reader: Arc<dyn SoundFileReader>,
) -> Task<Message> {
    let picked = dialogs.map(|d| {
        d.pick_filtered(
            false,
            FileFilter {
                name: "Favorites ZIP",
                extensions: &["zip"],
            },
        )
    });
    Task::perform(
        async move {
            let result = match picked {
                Some(picked) => read(picked.await, reader).await,
                None => Err("File selection is unavailable."),
            };
            Action::ArchivePicked(view, ticket, result)
        },
        command,
    )
}

fn label(raw: &str) -> String {
    raw.chars().filter(|c|!c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}')).take(64).collect()
}

fn source(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(label))
        .unwrap_or_default()
}

pub(super) fn view<'a>(
    view: EffectId,
    ticket: &ArchiveTicket,
    review: Option<&Review>,
) -> Element<'a, Message> {
    let cancel = secondary("Cancel").on_press(command(Action::CancelArchive(ticket.clone())));
    let Some(review) = review else {
        return column![text("Reading Favorites ZIP…"), cancel]
            .spacing(8)
            .into();
    };
    let count = review.items.len();
    let copies = review
        .items
        .iter()
        .filter(|item| item.restore.is_some())
        .count();
    let mut rows = Column::new().spacing(10);
    for item in review.items.iter().take(PREVIEW) {
        let name = label(&item.name);
        let host = source(item.import_url());
        let tags = item
            .tags
            .iter()
            .take(3)
            .map(|t| format!("#{}", label(t)))
            .collect::<Vec<_>>()
            .join(" ");
        let detail = if item.restore.is_some() {
            "file available"
        } else {
            "URL only"
        };
        rows = rows.push(
            column![
                text(if name.is_empty() {
                    item.kind.clone()
                } else {
                    name
                })
                .size(15),
                text(format!("{host} · {} · {detail}", item.kind)).size(13)
            ]
            .spacing(2),
        );
        if !tags.is_empty() {
            rows = rows.push(text(tags).size(12));
        }
    }
    if count > PREVIEW {
        rows = rows.push(text(format!(
            "Showing the first {PREVIEW} of {count} candidates."
        )));
    }
    column![
        text(format!(
            "{count} candidates · {copies} files available · {} skipped",
            review.skipped
        )),
        text("Import sends all candidates to your instance. Files are uploaded only for newly created favorites that are unavailable. Existing favorites are skipped.")
            .size(13),
        row![
            primary("Import archive").on_press_maybe(
                (count > 0).then(|| command(Action::ConfirmArchive(view, ticket.clone())))
            ),
            cancel,
        ]
        .spacing(8),
        scrollable(rows).height(Fill),
    ]
    .spacing(8)
    .height(Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(name: &str, size: u64) -> PickedFile {
        PickedFile {
            path: name.into(),
            name: name.into(),
            size,
            content_type: "application/octet-stream".into(),
        }
    }
    #[test]
    fn selects_only_one_bounded_archive() {
        let zip = file("Favorites.ZIP", FILE_BUDGET as u64);
        assert_eq!(single(vec![]), Ok(None));
        assert_eq!(single(vec![zip.clone()]), Ok(Some(zip.clone())));
        assert_eq!(single(vec![zip.clone(), file("a.png", 9)]), Err(SELECT_ONE));
        assert_eq!(single(vec![zip.clone(), zip]), Err(SELECT_ONE));
        assert_eq!(single(vec![file("links.txt", 10)]), Err(SELECT_ONE));
        assert_eq!(
            single(vec![file("a.zip", FILE_BUDGET as u64 + 1)]),
            Err(TOO_LARGE)
        );
    }
    #[test]
    fn reads_only_the_chosen_path_with_the_archive_budget() {
        struct FakeReader;
        impl SoundFileReader for FakeReader {
            fn read(
                &self,
                path: std::path::PathBuf,
                max_bytes: usize,
            ) -> iced::futures::future::BoxFuture<
                'static,
                Result<flaxative_core::voice::SoundBytes, crate::files::FileError>,
            > {
                assert_eq!(path, std::path::Path::new("chosen.zip"));
                assert_eq!(max_bytes, FILE_BUDGET);
                Box::pin(async { Err(crate::files::FileError::TooLarge) })
            }
        }
        let result = iced::futures::executor::block_on(read(
            vec![file("chosen.zip", 10)],
            Arc::new(FakeReader),
        ));
        assert_eq!(result.err(), Some(TOO_LARGE));
    }

    #[test]
    fn preview_omits_credentials_paths_and_queries() {
        assert_eq!(
            source("https://example.org/private?token=secret#fragment"),
            "example.org"
        );
        assert_eq!(label("Cat\n\u{202e}gif"), "Catgif");
        assert_eq!(label(&"a".repeat(400)).len(), 64);
    }
}
