//! Foreground overlays scoped to a retained source revision.
use std::ops::Range;

use gpui::{HighlightStyle, rgb};
use ropey::Rope;

pub const MAX_SOURCE_HIGHLIGHT_SPANS: usize = 4096;

#[derive(Clone, Copy)]
pub enum SourceHighlightLayer {
    Lexical,
    Semantic,
}

#[derive(Clone, Copy)]
pub struct SourceHighlightSpan {
    pub start: u32,
    pub end: u32,
    pub foreground: u32,
}

const _: () = assert!(std::mem::size_of::<SourceHighlightSpan>() == 12);

#[derive(Debug, Eq, PartialEq)]
pub enum SourceHighlightError {
    InvalidRange,
    LimitExceeded,
}

pub(super) struct SourceHighlights {
    pub(super) revision: i64,
    lexical: Vec<SourceHighlightSpan>,
    semantic: Vec<SourceHighlightSpan>,
}

impl SourceHighlights {
    pub(super) fn new(revision: i64) -> Self {
        Self {
            revision,
            lexical: Vec::new(),
            semantic: Vec::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.lexical.is_empty() && self.semantic.is_empty()
    }

    pub(super) fn lexical(&self) -> &[SourceHighlightSpan] {
        &self.lexical
    }

    pub(super) fn replace(&mut self, layer: SourceHighlightLayer, spans: Vec<SourceHighlightSpan>) {
        let slot = match layer {
            SourceHighlightLayer::Lexical => &mut self.lexical,
            SourceHighlightLayer::Semantic => &mut self.semantic,
        };
        *slot = spans;
    }

    /// Compose foreground into the native style runs. Each visible group has
    /// full coverage, including default-style bytes between existing runs.
    pub(super) fn compose(
        &self,
        styles: Vec<(Range<usize>, HighlightStyle)>,
        groups: impl IntoIterator<Item = Range<usize>>,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut result = Vec::with_capacity(styles.len());
        let mut styles = styles.into_iter().peekable();
        for group in groups {
            let mut offset = group.start;
            let mut layers = [&self.lexical[..], &self.semantic[..]]
                .map(|spans| &spans[spans.partition_point(|span| span.end as usize <= offset)..]);
            while offset < group.end {
                while styles.peek().is_some_and(|(range, _)| range.end <= offset) {
                    styles.next();
                }
                let (mut end, mut style) = match styles.peek() {
                    Some((range, style)) if range.start <= offset => {
                        (group.end.min(range.end), *style)
                    }
                    Some((range, _)) => (group.end.min(range.start), HighlightStyle::default()),
                    None => (group.end, HighlightStyle::default()),
                };
                for spans in &mut layers {
                    while let Some(span) = spans.first() {
                        if span.end as usize > offset {
                            break;
                        }
                        *spans = &spans[1..];
                    }
                    if let Some(span) = spans.first() {
                        if span.start as usize <= offset {
                            end = end.min(span.end as usize);
                            style.color = Some(rgb(span.foreground).into());
                        } else {
                            end = end.min(span.start as usize);
                        }
                    }
                }
                result.push((offset..end, style));
                offset = end;
            }
        }
        result
    }
}

/// Valid source coordinates never split a Unicode scalar or CRLF pair.
pub(super) fn is_source_boundary(text: &Rope, offset: usize) -> bool {
    text.is_char_boundary(offset)
        && (offset == 0 || text.get_byte(offset) != Some(b'\n') || text.byte(offset - 1) != b'\r')
}

pub(super) fn validate(
    text: &Rope,
    spans: &[SourceHighlightSpan],
) -> Result<(), SourceHighlightError> {
    validate_ranges(text.len(), |offset| is_source_boundary(text, offset), spans)
}

/// Check an incoming initial foreground before its native editor is attached.
#[doc(hidden)]
pub fn validate_initial_source_highlights(
    text: &str,
    spans: &[SourceHighlightSpan],
) -> Result<(), SourceHighlightError> {
    validate_ranges(
        text.len(),
        |offset| {
            text.is_char_boundary(offset)
                && (offset == 0 || text.as_bytes().get(offset - 1..offset + 1) != Some(b"\r\n"))
        },
        spans,
    )
}

fn validate_ranges(
    text_len: usize,
    is_boundary: impl Fn(usize) -> bool,
    spans: &[SourceHighlightSpan],
) -> Result<(), SourceHighlightError> {
    if spans.len() > MAX_SOURCE_HIGHLIGHT_SPANS {
        return Err(SourceHighlightError::LimitExceeded);
    }

    let mut previous_end = 0;
    for span in spans {
        let start = span.start as usize;
        let end = span.end as usize;
        if start < previous_end
            || start >= end
            || end > text_len
            || span.foreground > 0xff_ffff
            || !is_boundary(start)
            || !is_boundary(end)
        {
            return Err(SourceHighlightError::InvalidRange);
        }
        previous_end = end;
    }
    Ok(())
}
