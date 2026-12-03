//! Bounded service-neutral completion edits for one retained document.
use crate::{editor_document::Edit, v1::EditorSelection};
use binprot::macros::BinProtWrite;

pub const MAX_CANDIDATES: usize = 32;
pub const MAX_LABEL_BYTES: usize = 256;
pub const MAX_DETAIL_BYTES: usize = 128;
pub const MAX_REPLACEMENT_BYTES: usize = 16_384;
pub const MAX_PAYLOAD_BYTES: usize = 65_536;

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct Candidate {
    pub label: String,
    pub edit: Edit,
    pub selection: EditorSelection,
}

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct DescribedCandidate {
    pub candidate: Candidate,
    pub detail: Option<String>,
}

impl From<Candidate> for DescribedCandidate {
    fn from(candidate: Candidate) -> Self {
        Self {
            candidate,
            detail: None,
        }
    }
}
