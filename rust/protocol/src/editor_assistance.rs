//! Text-free native observations and bounded service-neutral reply admission.
use crate::v1::EditorSelection;
use binprot::macros::BinProtWrite;

pub const MAX_REPLY_BYTES: usize = 65_536;
pub const MAX_REPLY_RANGES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Trigger {
    Initial,
    SourceChanged,
    SelectionChanged,
    EligibilityChanged,
    Explicit,
    AtPointer(i64),
    PointerLeft,
}

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub struct Context {
    pub revision: i64,
    pub selection: EditorSelection,
    pub composition: Option<EditorSelection>,
    pub focused: bool,
    pub available: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub struct Observation {
    pub request_id: i64,
    pub view_generation: i64,
    pub caller_generation: Option<i64>,
    pub context: Context,
    pub trigger: Trigger,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub struct Range {
    pub start: i64,
    pub end: i64,
}

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct Reply {
    pub text: String,
    pub ranges: Vec<Range>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Mode {
    Disabled,
    Enabled(Option<i64>),
}

#[derive(Clone, PartialEq, BinProtWrite)]
pub enum Request {
    Configure(Mode),
    Trigger,
    Await,
    CancelWait,
    Cancel(i64, i64),
    Resolve(i64, i64, Reply),
    PublishDiagnostics(i64, i64, Vec<crate::editor_diagnostic::Entry>),
    PresentCompletion(i64, i64, Vec<crate::editor_completion::Candidate>),
    DismissCompletion(i64, i64),
    PresentInformation(i64, i64, Option<Range>, crate::editor_information::Content),
    DismissInformation(i64, i64),
    TriggerAtPointer,
    PresentDescribedCompletion(i64, i64, Vec<crate::editor_completion::DescribedCandidate>),
    PresentCompletionWithEditorStrip(i64, i64, Vec<crate::editor_completion::DescribedCandidate>),
    PresentStyledCompletion(
        i64,
        i64,
        crate::editor_completion::Placement,
        crate::editor_completion::Appearance,
        Vec<crate::editor_completion::DescribedCandidate>,
    ),
}

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Response {
    Ack,
    Observed(Observation),
    WaitCancelled,
}
