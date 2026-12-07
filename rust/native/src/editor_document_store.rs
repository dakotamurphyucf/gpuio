//! Native session metadata and detached drafts for bound source editors.
use gpui_base::input::{
    MAX_SOURCE_HIGHLIGHT_SPANS, SourceHighlightError, SourceHighlightSpan,
    validate_initial_source_highlights,
};
use gpuio_protocol::{
    editor_document::*,
    v1::{EditorSelection, MAX_TEXT_BYTES},
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

pub(crate) const MAX_OPEN: usize = 32;
// Reserve the detached lexical layer up front so removing its mounted view
// cannot enlarge the session's reservation during a validated tree update.
pub(crate) const RESERVED_BYTES: usize =
    4 * MAX_TEXT_BYTES + MAX_HIGHLIGHT_SPANS * std::mem::size_of::<SourceHighlightSpan>();
const RETAINED_INTERVALS: usize = 32;
pub(crate) type ChangeResponse = (i64, Response);

#[derive(Default)]
struct Changes {
    latest: i64,
    oldest: i64,
    ends: VecDeque<i64>,
    waiting: Option<i64>,
}

impl Changes {
    fn observe(&mut self, revision: i64) -> Option<ChangeResponse> {
        if revision <= self.latest {
            return None;
        }
        if self.ends.len() == RETAINED_INTERVALS {
            self.oldest = self.ends.pop_front().expect("full revision journal");
        }
        self.ends.push_back(revision);
        self.latest = revision;
        self.waiting
            .take()
            .map(|id| (id, Response::RevisionAdvanced(revision)))
    }

    fn await_after(&mut self, after: i64, correlation: i64) -> Result<Option<Response>, Error> {
        if after > self.latest || after < 0 {
            return Err(Error::StaleRevision);
        }
        if self.waiting.is_some() {
            return Err(Error::Busy);
        }
        if after < self.oldest {
            return Ok(Some(Response::ResnapshotRequired));
        }
        if let Some(revision) = self.ends.iter().copied().find(|revision| *revision > after) {
            return Ok(Some(Response::RevisionAdvanced(revision)));
        }
        self.waiting = Some(correlation);
        Ok(None)
    }
}

#[derive(Clone)]
pub(crate) struct Draft {
    pub revision: i64,
    pub text: Arc<str>,
    pub selection: EditorSelection,
    pub composition: Option<EditorSelection>,
    pub lexical: Vec<SourceHighlightSpan>,
    /// The last painted placement offset. Native layout clamps it on remount.
    pub viewport: Option<gpui::Point<gpui::Pixels>>,
}

impl Draft {
    fn plain(revision: i64, text: Arc<str>) -> Self {
        Self {
            revision,
            text,
            selection: EditorSelection { anchor: 0, head: 0 },
            composition: None,
            lexical: Vec::new(),
            viewport: None,
        }
    }
}

pub(crate) type Live<'a> = (Attachment, &'a Draft);

enum Placement {
    Detached(Draft),
    Attached(Attachment),
}

struct Persisted {
    version: String,
    text: Arc<str>,
}

struct PendingSave {
    sequence: i64,
    revision: i64,
    text: Arc<str>,
}

struct Document {
    incarnation: i64,
    placement: Placement,
    persisted: Option<Persisted>,
    checkpoint: i64,
    late_ack_revision: Option<i64>,
    pending: Option<PendingSave>,
    last_sequence: i64,
    changes: Changes,
    assistance: crate::editor_document_assistance::State,
}

impl Document {
    fn guard(&self, handle: &Handle, draft: &Draft) -> Guard {
        Guard {
            document: handle.clone(),
            revision: draft.revision,
            checkpoint: self.checkpoint,
        }
    }

    fn draft<'a>(&'a self, live: Option<Live<'a>>) -> Result<&'a Draft, Error> {
        match (&self.placement, live) {
            (Placement::Detached(draft), None) => Ok(draft),
            (Placement::Attached(placed), Some((actual, draft))) if *placed == actual => Ok(draft),
            _ => Err(Error::StaleView),
        }
    }

    fn backing(&self) -> Backing {
        self.persisted.as_ref().map_or(Backing::Unbacked, |saved| {
            Backing::Version(saved.version.clone())
        })
    }

    fn status(&self, draft: &Draft) -> Status {
        if draft.composition.is_some() {
            Status::Composing
        } else if self.late_ack_revision != Some(draft.revision)
            && self
                .persisted
                .as_ref()
                .is_some_and(|saved| saved.text == draft.text)
        {
            Status::Clean
        } else {
            Status::Dirty
        }
    }

    fn snapshot(&self, handle: &Handle, draft: &Draft) -> Snapshot {
        Snapshot {
            guard: self.guard(handle, draft),
            text: draft.text.to_string(),
            selection: draft.selection.clone(),
            composition: draft.composition.clone(),
            status: self.status(draft),
            backing: self.backing(),
            attachment: match self.placement {
                Placement::Detached(_) => None,
                Placement::Attached(attachment) => Some(attachment),
            },
        }
    }

    fn require_guard(&self, expected: &Guard, draft: &Draft) -> Result<(), Error> {
        if expected.revision != draft.revision || expected.checkpoint != self.checkpoint {
            return Err(Error::StaleGuard);
        }
        Ok(())
    }
}

/// A fully checked reload, consumed within the same native dispatch turn.
pub(crate) struct Reload {
    handle: Handle,
    checkpoint: i64,
    version: String,
    pub draft: Draft,
}

pub(crate) enum Dispatch {
    Complete(Response),
    Reload(Reload),
    Closed(Response, Option<ChangeResponse>),
}

#[derive(Default)]
pub(crate) struct Store {
    documents: BTreeMap<String, Document>,
    last_incarnation: i64,
}

impl Store {
    pub fn request(
        &mut self,
        request: Request,
        live: Option<Live<'_>>,
        available: usize,
    ) -> Result<Dispatch, Error> {
        let response = match request {
            Request::Open(id, text, backing) => {
                Response::Opened(self.open(id, text, backing, available)?)
            }
            Request::OpenWithLexical(id, text, backing, spans) => {
                Response::Opened(self.open_with_lexical(id, text, backing, available, spans)?)
            }
            Request::Read(handle) => Response::Snapshot(self.read(&handle, live)?),
            Request::PrepareSave(handle) => {
                Response::SavePrepared(self.prepare_save(&handle, live)?)
            }
            Request::AcknowledgeSave(handle, sequence, outcome) => {
                Response::SaveAcknowledged(self.acknowledge(&handle, sequence, outcome, live)?)
            }
            Request::Reload(guard, policy, text, version) => {
                return self
                    .prepare_reload(guard, policy, text, version, live)
                    .map(Dispatch::Reload);
            }
            Request::Close(guard, policy) => {
                let (response, waiter) = self.close(&guard, policy)?;
                return Ok(Dispatch::Closed(response, waiter));
            }
            Request::AwaitChanges(..) | Request::CancelChanges => return Err(Error::NativeFailure),
            // Source edits, navigation and highlighting execute on the exact live view.
            Request::Edit(..)
            | Request::Navigate(..)
            | Request::SetHighlights(..)
            | Request::Assistance(..)
            | Request::Anchor(..) => {
                return Err(Error::StaleView);
            }
        };
        Ok(Dispatch::Complete(response))
    }

    pub fn reserved_bytes(&self) -> usize {
        self.documents.len() * RESERVED_BYTES
    }

    pub fn open(
        &mut self,
        id: String,
        text: String,
        backing: Backing,
        session_available_bytes: usize,
    ) -> Result<Handle, Error> {
        self.open_with_lexical(id, text, backing, session_available_bytes, Vec::new())
    }

    fn open_with_lexical(
        &mut self,
        id: String,
        text: String,
        backing: Backing,
        session_available_bytes: usize,
        spans: Vec<HighlightSpan>,
    ) -> Result<Handle, Error> {
        validate_identity(&id)?;
        validate_source(&text)?;
        if let Backing::Version(version) = &backing {
            validate_identity(version)?;
        }
        if self.documents.contains_key(&id) {
            return Err(Error::AlreadyOpen);
        }
        if self.documents.len() >= MAX_OPEN || session_available_bytes < RESERVED_BYTES {
            return Err(Error::LimitExceeded);
        }
        let lexical = compact_highlights(spans)?;
        validate_initial_source_highlights(&text, &lexical).map_err(highlight_error)?;
        let incarnation = self
            .last_incarnation
            .checked_add(1)
            .ok_or(Error::RevisionExhausted)?;
        let text: Arc<str> = text.into();
        let persisted = match backing {
            Backing::Unbacked => None,
            Backing::Version(version) => Some(Persisted {
                version,
                text: text.clone(),
            }),
        };
        let document = Document {
            incarnation,
            placement: Placement::Detached(Draft {
                lexical,
                ..Draft::plain(0, text)
            }),
            persisted,
            checkpoint: 0,
            late_ack_revision: None,
            pending: None,
            last_sequence: 0,
            changes: Changes::default(),
            assistance: crate::editor_document_assistance::State::default(),
        };
        self.documents.insert(id.clone(), document);
        self.last_incarnation = incarnation;
        Ok(Handle { id, incarnation })
    }

    fn get(&self, handle: &Handle) -> Result<&Document, Error> {
        self.documents
            .get(&handle.id)
            .filter(|document| document.incarnation == handle.incarnation)
            .ok_or(Error::StaleDocument)
    }

    fn get_mut(&mut self, handle: &Handle) -> Result<&mut Document, Error> {
        self.documents
            .get_mut(&handle.id)
            .filter(|document| document.incarnation == handle.incarnation)
            .ok_or(Error::StaleDocument)
    }

    pub fn attachment(&self, handle: &Handle) -> Result<Option<Attachment>, Error> {
        Ok(match self.get(handle)?.placement {
            Placement::Detached(_) => None,
            Placement::Attached(attachment) => Some(attachment),
        })
    }

    pub fn attach(&mut self, handle: &Handle, attachment: Attachment) -> Result<Draft, Error> {
        let document = self.get_mut(handle)?;
        if matches!(document.placement, Placement::Attached(_)) {
            return Err(Error::Mounted);
        }
        let Placement::Detached(seed) =
            std::mem::replace(&mut document.placement, Placement::Attached(attachment))
        else {
            unreachable!("validated detached document");
        };
        document.assistance.attach();
        Ok(seed)
    }

    pub fn assistance(
        &mut self,
        handle: &Handle,
        attachment: Attachment,
    ) -> Result<&mut crate::editor_document_assistance::State, Error> {
        let document = self.get_mut(handle)?;
        if !matches!(document.placement, Placement::Attached(actual) if actual == attachment) {
            return Err(Error::StaleView);
        }
        Ok(&mut document.assistance)
    }

    pub fn assistance_state(
        &self,
        handle: &Handle,
        attachment: Attachment,
    ) -> Result<&crate::editor_document_assistance::State, Error> {
        let document = self.get(handle)?;
        if !matches!(document.placement, Placement::Attached(actual) if actual == attachment) {
            return Err(Error::StaleView);
        }
        Ok(&document.assistance)
    }

    pub fn attachment_generation(
        &self,
        handle: &Handle,
        attachment: Attachment,
    ) -> Result<i64, Error> {
        let document = self.get(handle)?;
        if !matches!(document.placement, Placement::Attached(actual) if actual == attachment) {
            return Err(Error::StaleView);
        }
        Ok(document.assistance.view_generation())
    }

    pub fn await_changes(
        &mut self,
        handle: &Handle,
        after: i64,
        correlation: i64,
    ) -> Result<Option<Response>, Error> {
        self.get_mut(handle)?
            .changes
            .await_after(after, correlation)
    }

    pub fn cancel_changes(&mut self, correlation: i64) -> Option<ChangeResponse> {
        let document = self
            .documents
            .values_mut()
            .find(|document| document.changes.waiting == Some(correlation))?;
        document.changes.waiting = None;
        Some((correlation, Response::ChangesCancelled))
    }

    pub fn observe(
        &mut self,
        handle: &Handle,
        attachment: Attachment,
        revision: i64,
    ) -> Option<ChangeResponse> {
        let document = self.get_mut(handle).ok()?;
        if matches!(document.placement, Placement::Attached(actual) if actual == attachment) {
            document.changes.observe(revision)
        } else {
            None
        }
    }

    pub fn detach(
        &mut self,
        handle: &Handle,
        attachment: Attachment,
        committed: Draft,
    ) -> Result<(Option<ChangeResponse>, Option<ChangeResponse>), Error> {
        let document = self.get_mut(handle)?;
        if !matches!(document.placement, Placement::Attached(current) if current == attachment) {
            return Err(Error::StaleView);
        }
        if committed.composition.is_some() {
            return Err(Error::Composing);
        }
        let change = document.changes.observe(committed.revision);
        let assistance = document.assistance.close(Error::StaleView);
        document.placement = Placement::Detached(committed);
        Ok((change, assistance))
    }

    pub fn read(&self, handle: &Handle, live: Option<Live<'_>>) -> Result<Snapshot, Error> {
        let document = self.get(handle)?;
        Ok(document.snapshot(handle, document.draft(live)?))
    }

    pub fn prepare_save(&mut self, handle: &Handle, live: Option<Live<'_>>) -> Result<Save, Error> {
        let document = self.get_mut(handle)?;
        let draft = document.draft(live)?;
        if draft.composition.is_some() {
            return Err(Error::Composing);
        }
        if document.pending.is_some() {
            return Err(Error::SaveInProgress);
        }
        let sequence = document
            .last_sequence
            .checked_add(1)
            .ok_or(Error::RevisionExhausted)?;
        let capture = Save {
            guard: document.guard(handle, draft),
            sequence,
            text: draft.text.to_string(),
            backing: document.backing(),
        };
        document.pending = Some(PendingSave {
            sequence,
            revision: draft.revision,
            text: draft.text.clone(),
        });
        document.last_sequence = sequence;
        Ok(capture)
    }

    pub fn acknowledge(
        &mut self,
        handle: &Handle,
        sequence: i64,
        outcome: SaveOutcome,
        live: Option<Live<'_>>,
    ) -> Result<SaveAcknowledgement, Error> {
        let document = self.get_mut(handle)?;
        let draft = document.draft(live)?;
        let revision = draft.revision;
        let composing = draft.composition.is_some();
        let Some(pending) = document
            .pending
            .as_ref()
            .filter(|save| save.sequence == sequence)
        else {
            return Err(Error::StaleSave);
        };
        let acknowledgement = match outcome {
            SaveOutcome::Conflict => SaveAcknowledgement::ConflictRecorded,
            SaveOutcome::Failed => SaveAcknowledgement::FailureRecorded,
            SaveOutcome::Persisted(version) => {
                validate_identity(&version)?;
                let checkpoint = document
                    .checkpoint
                    .checked_add(1)
                    .ok_or(Error::RevisionExhausted)?;
                let current = pending.revision == revision && !composing;
                document.persisted = Some(Persisted {
                    version,
                    text: pending.text.clone(),
                });
                document.checkpoint = checkpoint;
                document.late_ack_revision = (!current).then_some(revision);
                if current {
                    SaveAcknowledgement::SavedCurrent
                } else {
                    SaveAcknowledgement::SavedEarlier
                }
            }
        };
        document.pending = None;
        Ok(acknowledgement)
    }

    pub fn prepare_reload(
        &self,
        expected: Guard,
        policy: ReloadPolicy,
        text: String,
        version: String,
        live: Option<Live<'_>>,
    ) -> Result<Reload, Error> {
        let document = self.get(&expected.document)?;
        let draft = document.draft(live)?;
        document.require_guard(&expected, draft)?;
        if draft.composition.is_some() {
            return Err(Error::Composing);
        }
        if document.pending.is_some() {
            return Err(Error::SaveInProgress);
        }
        if policy == ReloadPolicy::IfClean && document.status(draft) != Status::Clean {
            return Err(Error::Dirty);
        }
        validate_source(&text)?;
        validate_identity(&version)?;
        let revision = draft
            .revision
            .checked_add(1)
            .ok_or(Error::RevisionExhausted)?;
        let checkpoint = document
            .checkpoint
            .checked_add(1)
            .ok_or(Error::RevisionExhausted)?;
        Ok(Reload {
            handle: expected.document,
            checkpoint,
            version,
            draft: Draft::plain(revision, text.into()),
        })
    }

    pub fn finish_reload(&mut self, reload: Reload) -> (Snapshot, Option<ChangeResponse>) {
        let document = self
            .get_mut(&reload.handle)
            .expect("reload owner checked in this turn");
        document.checkpoint = reload.checkpoint;
        document.late_ack_revision = None;
        document.persisted = Some(Persisted {
            version: reload.version,
            text: reload.draft.text.clone(),
        });
        if let Placement::Detached(draft) = &mut document.placement {
            *draft = reload.draft.clone();
        }
        let change = document.changes.observe(reload.draft.revision);
        (document.snapshot(&reload.handle, &reload.draft), change)
    }

    pub fn close(
        &mut self,
        expected: &Guard,
        policy: ClosePolicy,
    ) -> Result<(Response, Option<ChangeResponse>), Error> {
        let document = self.get(&expected.document)?;
        let Placement::Detached(draft) = &document.placement else {
            return Err(Error::Mounted);
        };
        document.require_guard(expected, draft)?;
        if document.pending.is_some() {
            return Err(Error::SaveInProgress);
        }
        if policy == ClosePolicy::RequireClean && document.status(draft) != Status::Clean {
            return Err(Error::Dirty);
        }
        let response = match policy {
            ClosePolicy::Recover => {
                Response::Recovered(document.snapshot(&expected.document, draft))
            }
            ClosePolicy::RequireClean | ClosePolicy::Discard => Response::Closed,
        };
        let change = document
            .changes
            .waiting
            .map(|id| (id, Response::Failed(Error::Closed)));
        self.documents.remove(&expected.document.id);
        Ok((response, change))
    }

    pub fn shutdown(&mut self) -> Vec<ChangeResponse> {
        std::mem::take(&mut self.documents)
            .into_values()
            .filter_map(|document| document.changes.waiting)
            .map(|id| (id, Response::Failed(Error::Closed)))
            .collect()
    }
}

pub(crate) fn validate_source(text: &str) -> Result<(), Error> {
    if text.len() > MAX_TEXT_BYTES {
        Err(Error::LimitExceeded)
    } else if text.contains('\0') {
        Err(Error::InvalidText)
    } else {
        Ok(())
    }
}

pub(crate) fn compact_highlights(
    spans: Vec<HighlightSpan>,
) -> Result<Vec<SourceHighlightSpan>, Error> {
    const _: () = assert!(MAX_HIGHLIGHT_SPANS == MAX_SOURCE_HIGHLIGHT_SPANS);
    if spans.len() > MAX_HIGHLIGHT_SPANS {
        return Err(Error::LimitExceeded);
    }
    let compact = |value| u32::try_from(value).map_err(|_| Error::InvalidRange);
    let mut result = Vec::with_capacity(spans.len());
    for span in spans {
        result.push(SourceHighlightSpan {
            start: compact(span.start)?,
            end: compact(span.end)?,
            foreground: compact(span.foreground)?,
        });
    }
    Ok(result)
}

pub(crate) fn highlight_error(error: SourceHighlightError) -> Error {
    match error {
        SourceHighlightError::InvalidRange => Error::InvalidRange,
        SourceHighlightError::LimitExceeded => Error::LimitExceeded,
    }
}

pub(crate) fn validate_identity(text: &str) -> Result<(), Error> {
    if text.is_empty() || text.len() > MAX_IDENTITY_BYTES || text.contains('\0') {
        return Err(Error::InvalidText);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpuio_protocol::{NodeId, WindowId};

    #[test]
    fn initial_lexical_is_validated_and_reload_discards_it_before_attach() {
        let mut store = Store::default();
        let source = "aλ\r\n";
        let span = |start, end| HighlightSpan {
            start,
            end,
            foreground: 7,
        };
        let open = |store: &mut Store, available, spans| {
            store.open_with_lexical(
                "source".into(),
                source.into(),
                Backing::Unbacked,
                available,
                spans,
            )
        };
        for (start, end) in [(2, 3), (0, 4), (0, 6)] {
            assert_eq!(
                open(&mut store, usize::MAX, vec![span(start, end)]),
                Err(Error::InvalidRange)
            );
        }
        assert_eq!(
            open(&mut store, RESERVED_BYTES - 1, vec![span(1, 3)]),
            Err(Error::LimitExceeded)
        );
        assert_eq!(store.last_incarnation, 0);
        assert_eq!(store.reserved_bytes(), 0);

        let handle = open(&mut store, RESERVED_BYTES, vec![span(1, 3)]).unwrap();
        assert_eq!(store.reserved_bytes(), RESERVED_BYTES);
        let guard = store.read(&handle, None).unwrap().guard;
        let reload = store
            .prepare_reload(
                guard,
                ReloadPolicy::DiscardLocal,
                source.into(),
                "v2".into(),
                None,
            )
            .unwrap();
        store.finish_reload(reload);
        assert_eq!(store.reserved_bytes(), RESERVED_BYTES);
        let draft = store.attach(&handle, placement(1)).unwrap();
        assert!(draft.lexical.is_empty());
        assert_eq!(draft.revision, 1);
    }

    fn placement(generation: i64) -> Attachment {
        Attachment {
            window: WindowId::from_parts(0, 1).unwrap(),
            node: NodeId::from_parts(1, generation).unwrap(),
        }
    }

    fn open(store: &mut Store, id: &str) -> Handle {
        store
            .open(
                id.into(),
                "draft".into(),
                Backing::Version("v1".into()),
                RESERVED_BYTES,
            )
            .unwrap()
    }

    #[test]
    fn journal_replays_intervals_and_reports_retention_boundary() {
        let mut changes = Changes::default();
        assert_eq!(changes.await_after(0, 1), Ok(None));
        assert_eq!(changes.await_after(0, 2), Err(Error::Busy));
        assert_eq!(changes.observe(3), Some((1, Response::RevisionAdvanced(3))));
        assert_eq!(
            changes.await_after(1, 3),
            Ok(Some(Response::RevisionAdvanced(3)))
        );
        assert_eq!(changes.observe(2), None);
        for advance in 4..=35 {
            assert_eq!(changes.observe(advance), None);
        }
        assert_eq!(changes.ends.len(), RETAINED_INTERVALS);
        assert_eq!(
            changes.await_after(2, 4),
            Ok(Some(Response::ResnapshotRequired))
        );
        assert_eq!(
            changes.await_after(3, 5),
            Ok(Some(Response::RevisionAdvanced(4)))
        );
        assert_eq!(changes.await_after(36, 6), Err(Error::StaleRevision));
        assert_eq!(changes.await_after(35, 7), Ok(None));
        assert_eq!(
            changes.observe(i64::MAX),
            Some((7, Response::RevisionAdvanced(i64::MAX)))
        );
        assert_eq!(changes.await_after(i64::MAX, 8), Ok(None));
        assert_eq!(changes.observe(i64::MAX), None);
        assert_eq!(changes.waiting, Some(8));
    }

    #[test]
    fn cancelling_by_correlation_cannot_complete_a_new_waiter() {
        let mut store = Store::default();
        let handle = open(&mut store, "file");
        let attachment = placement(1);
        assert_eq!(store.await_changes(&handle, 0, 1), Ok(None));
        assert_eq!(
            store.cancel_changes(1),
            Some((1, Response::ChangesCancelled))
        );
        assert_eq!(store.await_changes(&handle, 0, 2), Ok(None));
        assert_eq!(store.cancel_changes(1), None);
        let attached = store.attach(&handle, attachment).unwrap();
        assert_eq!(store.observe(&handle, placement(2), 1), None);
        assert_eq!(
            store.observe(&handle, attachment, 1),
            Some((2, Response::RevisionAdvanced(1)))
        );
        assert_eq!(store.cancel_changes(2), None);
        assert_eq!(store.await_changes(&handle, 1, 3), Ok(None));
        let detached = Draft::plain(1, attached.text);
        assert_eq!(
            store.detach(&handle, attachment, detached),
            Ok((None, None))
        );
        let snapshot = store.read(&handle, None).unwrap();
        assert_eq!(
            store.close(&snapshot.guard, ClosePolicy::Discard),
            Ok((Response::Closed, Some((3, Response::Failed(Error::Closed)))))
        );
        assert_eq!(
            store.await_changes(&handle, 1, 4),
            Err(Error::StaleDocument)
        );
        let reopened = open(&mut store, "file");
        assert_eq!(store.await_changes(&reopened, 0, 5), Ok(None));
        assert_eq!(store.cancel_changes(3), None);
        assert_eq!(store.shutdown(), vec![(5, Response::Failed(Error::Closed))]);
    }

    #[test]
    fn save_ticket_outcomes_and_equal_text_at_a_later_revision() {
        let mut store = Store::default();
        let handle = open(&mut store, "file");
        let attachment = placement(1);
        let initial = store.attach(&handle, attachment).unwrap();
        let dirty = Draft::plain(1, "edited".into());
        let undo = Draft::plain(2, "draft".into());
        assert_eq!(
            store
                .read(&handle, Some((attachment, &dirty)))
                .unwrap()
                .status,
            Status::Dirty
        );
        assert_eq!(
            store
                .read(&handle, Some((attachment, &undo)))
                .unwrap()
                .status,
            Status::Clean
        );

        let ticket = store
            .prepare_save(&handle, Some((attachment, &initial)))
            .unwrap();
        let live = Some((attachment, &undo));
        assert!(matches!(
            store.prepare_save(&handle, live),
            Err(Error::SaveInProgress)
        ));
        assert!(matches!(
            store.acknowledge(&handle, ticket.sequence + 1, SaveOutcome::Failed, live),
            Err(Error::StaleSave)
        ));
        assert!(matches!(
            store.acknowledge(
                &handle,
                ticket.sequence,
                SaveOutcome::Persisted("v2".into()),
                live
            ),
            Ok(SaveAcknowledgement::SavedEarlier)
        ));
        let fenced = store.read(&handle, live).unwrap();
        assert_eq!(fenced.status, Status::Dirty);
        assert_eq!(fenced.backing, Backing::Version("v2".into()));
        assert!(matches!(
            store.acknowledge(&handle, ticket.sequence, SaveOutcome::Conflict, live),
            Err(Error::StaleSave)
        ));
        assert!(matches!(
            store.prepare_reload(
                ticket.guard,
                ReloadPolicy::DiscardLocal,
                "x".into(),
                "disk".into(),
                live
            ),
            Err(Error::StaleGuard)
        ));

        for (outcome, expected) in [
            (SaveOutcome::Conflict, SaveAcknowledgement::ConflictRecorded),
            (SaveOutcome::Failed, SaveAcknowledgement::FailureRecorded),
        ] {
            let ticket = store.prepare_save(&handle, live).unwrap();
            assert_eq!(
                store
                    .acknowledge(&handle, ticket.sequence, outcome, live)
                    .ok(),
                Some(expected)
            );
            let after = store.read(&handle, live).unwrap();
            assert_eq!(after.guard, fenced.guard);
            assert_eq!(after.status, fenced.status);
            assert_eq!(after.backing, fenced.backing);
        }

        let ticket = store.prepare_save(&handle, live).unwrap();
        assert!(matches!(
            store.acknowledge(
                &handle,
                ticket.sequence,
                SaveOutcome::Persisted("v3".into()),
                live
            ),
            Ok(SaveAcknowledgement::SavedCurrent)
        ));
        assert_eq!(store.read(&handle, live).unwrap().status, Status::Clean);
        assert!(matches!(
            store.prepare_reload(
                fenced.guard,
                ReloadPolicy::IfClean,
                "new".into(),
                "disk".into(),
                live
            ),
            Err(Error::StaleGuard)
        ));
    }

    #[test]
    fn detached_lifetime_guards_and_capacity_are_atomic() {
        let mut store = Store::default();
        assert!(matches!(
            store.open(
                "file".into(),
                "".into(),
                Backing::Unbacked,
                RESERVED_BYTES - 1
            ),
            Err(Error::LimitExceeded)
        ));
        assert_eq!(store.reserved_bytes(), 0);
        let handle = open(&mut store, "file");
        assert_eq!(handle.incarnation, 1);
        assert!(matches!(
            store.open("file".into(), "".into(), Backing::Unbacked, RESERVED_BYTES),
            Err(Error::AlreadyOpen)
        ));
        for index in 1..MAX_OPEN {
            open(&mut store, &format!("file-{index}"));
        }
        assert_eq!(store.reserved_bytes(), MAX_OPEN * RESERVED_BYTES);
        assert!(matches!(
            store.open(
                "overflow".into(),
                "".into(),
                Backing::Unbacked,
                RESERVED_BYTES
            ),
            Err(Error::LimitExceeded)
        ));

        let attachment = placement(1);
        let initial = store.attach(&handle, attachment).unwrap();
        assert!(matches!(
            store.attach(&handle, placement(2)),
            Err(Error::Mounted)
        ));
        let initial_guard = store
            .read(&handle, Some((attachment, &initial)))
            .unwrap()
            .guard;
        assert!(matches!(
            store.close(&initial_guard, ClosePolicy::Recover),
            Err(Error::Mounted)
        ));
        let mut dirty = Draft::plain(1, "λx".into());
        dirty.selection = EditorSelection { anchor: 3, head: 2 };
        let mut composing = dirty.clone();
        composing.composition = Some(EditorSelection { anchor: 0, head: 2 });
        assert!(matches!(
            store.prepare_save(&handle, Some((attachment, &composing))),
            Err(Error::Composing)
        ));
        assert!(matches!(
            store.detach(&handle, attachment, composing),
            Err(Error::Composing)
        ));
        assert!(matches!(
            store.detach(&handle, placement(2), dirty.clone()),
            Err(Error::StaleView)
        ));
        store.detach(&handle, attachment, dirty).unwrap();

        let detached = store.read(&handle, None).unwrap();
        assert_eq!(detached.selection, EditorSelection { anchor: 3, head: 2 });
        assert!(matches!(
            store.close(&initial_guard, ClosePolicy::Recover),
            Err(Error::StaleGuard)
        ));
        assert!(matches!(
            store.close(&detached.guard, ClosePolicy::RequireClean),
            Err(Error::Dirty)
        ));
        let attached = store.attach(&handle, placement(2)).unwrap();
        assert_eq!(attached.revision, detached.guard.revision);
        assert!(matches!(
            store.read(&handle, Some((attachment, &attached))),
            Err(Error::StaleView)
        ));
        store.detach(&handle, placement(2), attached).unwrap();

        let save = store.prepare_save(&handle, None).unwrap();
        assert!(matches!(
            store.close(&detached.guard, ClosePolicy::Recover),
            Err(Error::SaveInProgress)
        ));
        assert!(matches!(
            store.prepare_reload(
                detached.guard.clone(),
                ReloadPolicy::DiscardLocal,
                "new".into(),
                "disk".into(),
                None
            ),
            Err(Error::SaveInProgress)
        ));
        store
            .acknowledge(&handle, save.sequence, SaveOutcome::Failed, None)
            .unwrap();
        assert!(matches!(
            store.prepare_reload(
                detached.guard.clone(),
                ReloadPolicy::IfClean,
                "new".into(),
                "disk".into(),
                None
            ),
            Err(Error::Dirty)
        ));
        let reload = store
            .prepare_reload(
                detached.guard,
                ReloadPolicy::DiscardLocal,
                "new".into(),
                "disk".into(),
                None,
            )
            .unwrap();
        let (loaded, _) = store.finish_reload(reload);
        assert_eq!(loaded.status, Status::Clean);
        assert_eq!(loaded.selection, EditorSelection { anchor: 0, head: 0 });
        assert!(
            matches!(store.close(&loaded.guard, ClosePolicy::Recover), Ok((Response::Recovered(snapshot), None)) if snapshot == loaded)
        );
        assert!(matches!(
            store.read(&handle, None),
            Err(Error::StaleDocument)
        ));
        assert_eq!(store.reserved_bytes(), (MAX_OPEN - 1) * RESERVED_BYTES);
        let reopened = open(&mut store, "file");
        assert_ne!(reopened.incarnation, handle.incarnation);
        store.shutdown();
        assert_eq!(store.reserved_bytes(), 0);
    }
}
