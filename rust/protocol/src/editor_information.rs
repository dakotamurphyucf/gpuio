//! Bounded text and foreground runs for read-only retained editor assistance.
use binprot::macros::BinProtWrite;

pub const MAX_HOVER_BYTES: usize = 4_096;
pub const MAX_STYLED_HOVER_BYTES: usize = 8_192;
pub const MAX_HOVER_SPANS: usize = 256;
pub const MAX_LABEL_BYTES: usize = 1_024;
pub const MAX_DOCUMENTATION_BYTES: usize = 4_096;
pub const MAX_PARAMETERS: usize = 16;
pub const MAX_SIGNATURES: usize = 8;
pub const MAX_PAYLOAD_BYTES: usize = 32_768;

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct Parameter {
    pub start: i64,
    pub end: i64,
}

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct Signature {
    pub label: String,
    pub parameters: Vec<Parameter>,
    pub documentation: Option<String>,
}

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub struct Signatures {
    pub signatures: Vec<Signature>,
    pub active_signature: i64,
    pub active_parameter: Option<i64>,
}

#[derive(Clone, Eq, PartialEq, BinProtWrite)]
pub enum Content {
    Hover(String),
    SignatureHelp(Signatures),
    StyledHover(crate::text_content::Content),
}
