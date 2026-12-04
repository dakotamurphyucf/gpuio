//! Wire values for native-owned source documents, separate from view commands.
use crate::{NodeId, WindowId, v1::EditorSelection};
use binprot::macros::BinProtWrite;
use std::fmt;

pub const MAX_IDENTITY_BYTES: usize = 256;
pub const MAX_EDITS: usize = 128;
pub const MAX_HIGHLIGHT_SPANS: usize = 4096;

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub struct Handle {
    pub id: String,
    pub incarnation: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub struct Attachment {
    pub window: WindowId,
    pub node: NodeId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum MountError {
    AlreadyMounted,
    StaleDocument,
}

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub struct Target {
    pub document: Handle,
    pub attachment: Attachment,
    pub revision: i64,
}

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct Edit {
    pub start: i64,
    pub end: i64,
    pub replacement: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Navigation {
    Select,
    Reveal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum HighlightLayer {
    Lexical,
    Semantic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub struct HighlightSpan {
    pub start: i64,
    pub end: i64,
    pub foreground: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub struct Guard {
    pub document: Handle,
    pub revision: i64,
    pub checkpoint: i64,
}

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Backing {
    Unbacked,
    Version(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Status {
    Clean,
    Dirty,
    Composing,
}

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct Snapshot {
    pub guard: Guard,
    pub text: String,
    pub selection: EditorSelection,
    pub composition: Option<EditorSelection>,
    pub status: Status,
    pub backing: Backing,
    pub attachment: Option<Attachment>,
}

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct Save {
    pub guard: Guard,
    pub sequence: i64,
    pub text: String,
    pub backing: Backing,
}

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub enum SaveOutcome {
    Persisted(String),
    Conflict,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum SaveAcknowledgement {
    SavedCurrent,
    SavedEarlier,
    ConflictRecorded,
    FailureRecorded,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum ReloadPolicy {
    IfClean,
    DiscardLocal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum ClosePolicy {
    RequireClean,
    Discard,
    Recover,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Error {
    Closed,
    StaleDocument,
    StaleGuard,
    StaleView,
    AlreadyOpen,
    InvalidText,
    LimitExceeded,
    Busy,
    RevisionExhausted,
    SaveInProgress,
    StaleSave,
    Composing,
    Mounted,
    Dirty,
    NativeFailure,
    StaleRevision,
    InvalidRange,
    InvalidSelection,
    NotEditable,
    ViewHidden,
    StaleRequest,
    AssistanceDisabled,
}

#[derive(Clone, PartialEq, BinProtWrite)]
pub enum Request {
    Open(String, String, Backing),
    Read(Handle),
    PrepareSave(Handle),
    AcknowledgeSave(Handle, i64, SaveOutcome),
    Reload(Guard, ReloadPolicy, String, String),
    Close(Guard, ClosePolicy),
    Edit(Target, Vec<Edit>, EditorSelection),
    Navigate(Target, Navigation, EditorSelection),
    AwaitChanges(Handle, i64),
    CancelChanges,
    SetHighlights(Target, HighlightLayer, Vec<HighlightSpan>),
    Assistance(Handle, crate::editor_assistance::Request),
    Anchor(Handle, crate::editor_anchor::Request),
    OpenWithLexical(String, String, Backing, Vec<HighlightSpan>),
}

impl Request {
    pub fn target(&self) -> Option<&Target> {
        match self {
            Self::Edit(target, ..)
            | Self::Navigate(target, ..)
            | Self::SetHighlights(target, ..) => Some(target),
            _ => None,
        }
    }

    pub fn document(&self) -> Option<&Handle> {
        match self {
            Self::Open(..) | Self::OpenWithLexical(..) | Self::CancelChanges => None,
            Self::Read(handle)
            | Self::PrepareSave(handle)
            | Self::AcknowledgeSave(handle, ..)
            | Self::AwaitChanges(handle, _)
            | Self::Assistance(handle, _)
            | Self::Anchor(handle, _) => Some(handle),
            Self::Reload(guard, ..) | Self::Close(guard, _) => Some(&guard.document),
            Self::Edit(target, ..)
            | Self::Navigate(target, ..)
            | Self::SetHighlights(target, ..) => Some(&target.document),
        }
    }
}

#[derive(Clone, PartialEq, BinProtWrite)]
pub enum Response {
    Opened(Handle),
    Snapshot(Snapshot),
    SavePrepared(Save),
    SaveAcknowledged(SaveAcknowledgement),
    Closed,
    Recovered(Snapshot),
    Failed(Error),
    RevisionAdvanced(i64),
    ResnapshotRequired,
    ChangesCancelled,
    HighlightsSet,
    Assistance(crate::editor_assistance::Response),
    Anchor(crate::editor_anchor::Response),
}

impl fmt::Debug for Request {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Open(..) => "Open",
            Self::Read(..) => "Read",
            Self::PrepareSave(..) => "PrepareSave",
            Self::AcknowledgeSave(..) => "AcknowledgeSave",
            Self::Reload(..) => "Reload",
            Self::Close(..) => "Close",
            Self::Edit(..) => "Edit",
            Self::Navigate(..) => "Navigate",
            Self::AwaitChanges(..) => "AwaitChanges",
            Self::CancelChanges => "CancelChanges",
            Self::SetHighlights(..) => "SetHighlights",
            Self::Assistance(..) => "Assistance",
            Self::Anchor(..) => "Anchor",
            Self::OpenWithLexical(..) => "OpenWithLexical",
        };
        formatter.write_str(name)
    }
}

impl fmt::Debug for Response {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Opened(..) => formatter.write_str("Opened"),
            Self::Snapshot(..) => formatter.write_str("Snapshot"),
            Self::SavePrepared(..) => formatter.write_str("SavePrepared"),
            Self::SaveAcknowledged(acknowledgement) => acknowledgement.fmt(formatter),
            Self::Closed => formatter.write_str("Closed"),
            Self::Recovered(..) => formatter.write_str("Recovered"),
            Self::Failed(error) => error.fmt(formatter),
            Self::RevisionAdvanced(revision) => formatter
                .debug_tuple("RevisionAdvanced")
                .field(revision)
                .finish(),
            Self::ResnapshotRequired => formatter.write_str("ResnapshotRequired"),
            Self::ChangesCancelled => formatter.write_str("ChangesCancelled"),
            Self::HighlightsSet => formatter.write_str("HighlightsSet"),
            Self::Assistance(..) => formatter.write_str("Assistance"),
            Self::Anchor(value) => formatter.debug_tuple("Anchor").field(value).finish(),
        }
    }
}
