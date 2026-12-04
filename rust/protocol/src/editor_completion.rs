//! Bounded service-neutral completion edits for one retained document.
use crate::{
    ResourceId,
    editor_document::Edit,
    v1::{ChoiceAppearance, Color, EditorSelection, Field, Style},
};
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, BinProtWrite)]
pub enum Placement {
    Caret,
    CaretOrEditorStrip,
}

#[derive(Clone, Debug, PartialEq, BinProtWrite)]
pub struct Appearance {
    pub choice: ChoiceAppearance,
    pub label: String,
    pub inset: f64,
    pub max_height: f64,
    pub heading_style: Vec<Style>,
    pub detail_style: Vec<Style>,
    pub heading_icon: Option<ResourceId>,
}

impl Appearance {
    pub const HEADING_HEIGHT: f32 = 27.;
    pub const BORDER_HEIGHT: f32 = 2.;

    pub fn valid(&self) -> bool {
        let row_font = (self.choice.row_height - 4.).min(18.);
        let text_style = |styles: &[Style], max_font| {
            styles.len() <= 8 && style_fields(styles, &[], |field| text_field(field, max_font))
        };
        valid_line(&self.label, MAX_LABEL_BYTES)
            && (0. ..=24.).contains(&self.inset)
            && (16. ..=128.).contains(&self.choice.row_height)
            && (f64::from(Self::HEADING_HEIGHT + Self::BORDER_HEIGHT)
                + 2. * self.inset
                + self.choice.row_height..=1024.)
                .contains(&self.max_height)
            && style_fields(&self.choice.popup_style, &[2], decoration_field)
            && style_fields(&self.choice.option_style, &[1, 2, 3, 6, 7], |field| {
                decoration_field(field) || text_field(field, row_font)
            })
            && text_style(&self.heading_style, 12.)
            && text_style(&self.detail_style, row_font)
    }
}

fn valid_line(value: &str, max_bytes: usize) -> bool {
    !value.is_empty() && value.len() <= max_bytes && !value.bytes().any(|byte| byte < 32)
}

fn style_fields(styles: &[Style], states: &[i64], valid: impl Fn(&Field) -> bool) -> bool {
    styles.iter().all(|style| match style {
        Style::Fields(fields) => fields.iter().all(&valid),
        Style::State(state, fields) if states.contains(state) => fields.iter().all(&valid),
        _ => false,
    })
}

fn text_field(field: &Field, max_font: f64) -> bool {
    match field {
        Field::Foreground(Color::Rgba(value)) => (0..=i64::from(u32::MAX)).contains(value),
        Field::FontSize(size) => (8. ..=max_font).contains(size),
        Field::FontFamily(name) => valid_line(name, 128),
        Field::FontWeight(weight) => (100..=900).contains(weight),
        _ => false,
    }
}

fn decoration_field(field: &Field) -> bool {
    matches!(
        field,
        Field::Background(_)
            | Field::Foreground(_)
            | Field::Opacity(_)
            | Field::BorderColor(_)
            | Field::Shadows(_)
            | Field::TopLeftRadius(_)
            | Field::TopRightRadius(_)
            | Field::BottomLeftRadius(_)
            | Field::BottomRightRadius(_)
            | Field::Cursor(_)
    )
}
