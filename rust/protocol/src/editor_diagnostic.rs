//! Bounded service-neutral editor diagnostics in original source bytes.
use crate::editor_assistance::Range;
use binprot::macros::BinProtWrite;

pub const MAX_ENTRIES: usize = 256;
pub const MAX_MESSAGE_BYTES: usize = 1_024;
pub const MAX_BATCH_BYTES: usize = 32_768;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, BinProtWrite)]
pub enum Severity {
    Hint,
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Eq, PartialEq, BinProtWrite)]
pub struct Entry {
    pub severity: Severity,
    pub range: Range,
    pub message: String,
}
