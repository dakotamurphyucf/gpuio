//! Visible geometry for one exact retained editor placement.
use crate::{editor_assistance::Range, editor_document::Attachment, editor_geometry::Snapshot};
use binprot::macros::BinProtWrite;

#[derive(Clone, Copy, Eq, PartialEq, BinProtWrite)]
pub enum Scope {
    Placement(Attachment, i64),
    Assistance(i64, i64),
}

impl Scope {
    pub fn revision(self) -> i64 {
        match self {
            Self::Placement(_, revision) | Self::Assistance(_, revision) => revision,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, BinProtWrite)]
pub enum Target {
    Caret,
    Range(Range),
    Diagnostic(i64, i64, Range),
}

#[derive(Clone, Copy, Eq, PartialEq, BinProtWrite)]
pub struct Query {
    pub scope: Scope,
    pub target: Target,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Unavailable {
    Hidden,
    Disabled,
    Unfocused,
    Composing,
    Unpainted,
    Clipped,
}

#[derive(Clone, Copy, Debug, PartialEq, BinProtWrite)]
pub enum Observation {
    Visible(Range, Snapshot),
    Unavailable(Unavailable),
}

impl Observation {
    pub fn is_valid_for(self, query: Query) -> bool {
        match self {
            Self::Unavailable(_) => true,
            Self::Visible(range, geometry) => {
                geometry.is_valid()
                    && (range.start != range.end || geometry.width == 0.)
                    && geometry.revision == query.scope.revision()
                    && match query.target {
                        Target::Caret => range.start == range.end,
                        Target::Range(expected) | Target::Diagnostic(_, _, expected) => {
                            range == expected
                        }
                    }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, BinProtWrite)]
pub enum Request {
    Read(Query),
    AwaitChange(Query, Observation),
    CancelWait,
}

#[derive(Clone, Copy, Debug, PartialEq, BinProtWrite)]
pub enum Response {
    Observed(Observation),
    WaitCancelled,
}
