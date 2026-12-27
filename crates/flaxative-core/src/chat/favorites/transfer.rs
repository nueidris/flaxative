//! Serial import of one confirmed review. The index never advances while a restore is pending.
use super::{
    ArchiveReview, ArchiveTicket, Change, Effects, Library, Reply, Request, Work, archive_metadata,
    normalize, settle,
};
use crate::{EffectId, TimerId};
use fluxer_proto::{Snowflake, models::favorites::Item};
use std::{collections::HashSet, sync::Arc, time::Duration};
use time::OffsetDateTime;

#[derive(Clone, PartialEq)]
pub(super) struct Transfer {
    pub(super) ticket: ArchiveTicket,
    review: ArchiveReview,
    order: Arc<Vec<usize>>,
    index: usize,
    now: OffsetDateTime,
    max_upload: u64,
    waiting: Option<(TimerId, Snowflake, u8)>,
}

impl Transfer {
    fn remaining(&self) -> usize {
        self.order.len().saturating_sub(self.index)
    }
    fn current(&self) -> &super::archive::Item {
        &self.review.0.items[self.order[self.index]]
    }
}

impl Library {
    pub fn archive_progress(&self) -> Option<&ArchiveTicket> {
        self.transfer.as_ref().map(|t| &t.ticket)
    }
    pub(crate) fn has_archive(&self) -> bool {
        self.archive.is_some() || self.transfer.is_some()
    }

    pub(crate) fn confirm_archive(
        &mut self,
        view: EffectId,
        ticket: &ArchiveTicket,
        now: OffsetDateTime,
        max_upload: u64,
        effects: &mut Effects<'_>,
    ) {
        if self.view != Some(view)
            || !self.ready
            || self.messages
            || self.busy()
            || !self.queue.is_empty()
            || self.editor.is_some()
        {
            return;
        }
        let Some((active, Some(review))) = &self.archive else {
            return;
        };
        if active != ticket {
            return;
        }
        let mut seen: HashSet<_> = self
            .known()
            .filter_map(|v| v.url.as_deref().and_then(normalize))
            .collect();
        let mut order = Vec::new();
        for (index, row) in review.0.items.iter().enumerate() {
            if seen.contains(row.import_url()) || seen.contains(&row.url) {
                continue;
            }
            seen.insert(row.import_url().to_owned());
            seen.insert(row.url.clone());
            order.push(index);
        }
        // Deduplicate in manifest order, then send oldest first. All undated rows
        // share the same final key, so ties and unusable dates retain their order.
        order.sort_by_cached_key(|&index| {
            archive_metadata::past_timestamp(&review.0.items[index], now).map_or(now, |(_, at)| at)
        });
        self.archive_outcomes = Some(Default::default());
        self.saved = 0;
        self.failed = 0;
        // The progress denominator includes rows rejected by parsing or deduplication.
        self.total = review.0.skipped + review.0.items.len();
        self.skipped = self.total - order.len();
        self.transfer = Some(Transfer {
            ticket: ticket.clone(),
            review: review.clone(),
            order: Arc::new(order),
            index: 0,
            now,
            max_upload,
            waiting: None,
        });
        self.archive = None;
        self.start_archive(effects);
    }

    fn start_archive(&mut self, effects: &mut Effects<'_>) {
        while let Some(t) = &mut self.transfer {
            if t.remaining() == 0 {
                self.transfer = None;
                let outcomes = self.archive_outcomes.get_or_insert_default();
                self.notice = if self.failed > 0 || outcomes.restore_failed > 0 {
                    "Archive import finished with errors."
                } else if outcomes.removed > 0 {
                    "Archive import finished. Some new favorites are no longer available."
                } else {
                    "Archive import finished."
                }
                .into();
                return;
            }
            let row = t.current();
            let metadata = archive_metadata::request_metadata(row, t.now);
            if let Some(value) = metadata {
                self.notice = "Importing reviewed Favorites…".into();
                self.send(Request::ArchiveCreate(value), Work::ArchiveCreate, effects);
                return;
            }
            self.skipped += 1;
            t.index += 1;
        }
    }

    pub(super) fn advance_archive(&mut self, effects: &mut Effects<'_>) {
        if let Some(t) = &mut self.transfer {
            t.index += 1;
            t.waiting = None;
            self.start_archive(effects);
        }
    }

    pub(super) fn archive_failure(&mut self, work: Work) {
        if let Work::ArchiveRestore(id) = work {
            if self.item(id).is_none() {
                self.archive_outcomes.get_or_insert_default().removed += 1;
            } else {
                self.archive_outcomes.get_or_insert_default().restore_failed += 1;
            }
        } else {
            self.failed += 1;
        }
    }

    pub(super) fn stop_archive(&mut self) {
        if let Some(t) = self.transfer.take() {
            self.skipped += t.remaining().saturating_sub(1);
        }
    }

    pub(crate) fn leave_archive(&mut self) {
        self.archive = None;
        if self.transfer.is_some() {
            self.stop_archive();
            self.pending = None;
            self.changes.clear();
            self.notice =
                "Import stopped. A request already sent may still finish. Refresh to check.".into();
        }
    }

    fn cache_archive_item(&mut self, item: &Item) {
        if self.item(item.id).is_some() {
            self.put(item, false);
        } else {
            self.insert(item);
        }
    }

    pub(super) fn archive_reply(
        &mut self,
        work: Work,
        reply: &Reply,
        changes: &[Change],
        effects: &mut Effects<'_>,
    ) {
        match (work, reply) {
            (Work::ArchiveCreate, Reply::ArchiveCreated(_, false)) => self.skipped += 1,
            (Work::ArchiveCreate, Reply::ArchiveCreated(item, true)) if item.kind != "message" => {
                self.saved += 1;
                if let Some(current) = settle(item, changes).filter(|v| v.kind == item.kind) {
                    let id = current.id;
                    self.cache_archive_item(&current);
                    self.resolve_archive(id, 0, effects);
                    return;
                }
                self.archive_outcomes.get_or_insert_default().removed += 1;
            }
            (Work::ArchiveRestore(id), Reply::ArchiveRestored(item, stored))
                if item.id == id && item.kind != "message" =>
            {
                if let Some(current) = settle(item, changes) {
                    self.cache_archive_item(&current);
                    if *stored {
                        self.archive_outcomes.get_or_insert_default().restored += 1;
                    } else {
                        self.archive_outcomes.get_or_insert_default().unchanged += 1;
                    }
                } else {
                    self.archive_outcomes.get_or_insert_default().removed += 1;
                }
            }
            _ => {
                self.archive_failure(work);
                self.stop_archive();
                self.notice = "Unexpected archive response. Refresh before retrying.".into();
                return;
            }
        }
        self.advance_archive(effects);
    }

    pub(crate) fn archive_timer(&mut self, timer: TimerId, effects: &mut Effects<'_>) {
        let Some((expected, id, polls)) = self.transfer.as_ref().and_then(|t| t.waiting) else {
            return;
        };
        if expected == timer {
            self.resolve_archive(id, polls, effects);
        }
    }

    fn resolve_archive(&mut self, id: Snowflake, polls: u8, effects: &mut Effects<'_>) {
        let Some(t) = self.transfer.as_ref() else {
            return;
        };
        let Some(item) = self.item(id) else {
            self.archive_outcomes.get_or_insert_default().removed += 1;
            self.advance_archive(effects);
            return;
        };
        let row = t.current();
        if let Some(file) = &row.restore
            && row.kind != "link"
            && item.kind != "link"
            && item.kind != "message"
            && item.content_hidden != Some(true)
        {
            match item.status.as_deref() {
                Some("resolving") if polls < 4 => {
                    let timer = effects.schedule(Duration::from_millis(1500));
                    if let Some(t) = &mut self.transfer {
                        t.waiting = Some((timer, id, polls + 1));
                    }
                    self.notice = "Waiting for the new favorite to resolve…".into();
                    return;
                }
                Some("unavailable") => {
                    if file.bytes.is_empty() || file.bytes.len() as u64 > t.max_upload {
                        self.archive_outcomes.get_or_insert_default().restore_failed += 1;
                        self.advance_archive(effects);
                        return;
                    }
                    let request = Request::ArchiveRestore {
                        id,
                        name: file.name.clone(),
                        mime: archive_metadata::checked_mime(row.content_type.as_deref())
                            .unwrap_or("application/octet-stream")
                            .to_owned(),
                        bytes: Arc::clone(&file.bytes),
                    };
                    if let Some(t) = &mut self.transfer {
                        t.waiting = None;
                    }
                    self.notice = "Restoring a newly created favorite…".into();
                    self.send(request, Work::ArchiveRestore(id), effects);
                    return;
                }
                _ => {}
            }
        }
        self.advance_archive(effects);
    }
}
