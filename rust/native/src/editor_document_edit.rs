//! Preflight for atomic source edits, in original UTF-8 byte coordinates.
use gpuio_protocol::{
    editor_document::{Edit, Error, MAX_EDITS},
    v1::{EditorSelection, MAX_TEXT_BYTES},
};
use std::ops::Range;

fn source_byte(value: i64, text: &str) -> Option<usize> {
    let offset = usize::try_from(value).ok()?;
    if !text.is_char_boundary(offset) {
        return None;
    }
    // Native cursors treat CRLF as one newline.
    if offset > 0 && text.as_bytes().get(offset - 1..offset + 1) == Some(b"\r\n") {
        return None;
    }
    Some(offset)
}

pub(super) fn selection(selection: &EditorSelection, text: &str) -> Result<(usize, usize), Error> {
    Ok((
        source_byte(selection.anchor, text).ok_or(Error::InvalidSelection)?,
        source_byte(selection.head, text).ok_or(Error::InvalidSelection)?,
    ))
}

pub(super) fn validate_assistance_ranges(
    text: &str,
    ranges: &[gpuio_protocol::editor_assistance::Range],
) -> Result<(), Error> {
    for range in ranges {
        if range.start > range.end
            || source_byte(range.start, text).is_none()
            || source_byte(range.end, text).is_none()
        {
            return Err(Error::InvalidRange);
        }
    }
    Ok(())
}

/// The output is transient, bounded, and constructed without touching native
/// undo, selections or source. The individual edits are kept for native replay.
pub(super) struct Prepared {
    pub edits: Vec<(Range<usize>, String)>,
    pub selection: (usize, usize),
}

pub(super) fn prepare(
    text: &str,
    edits: Vec<Edit>,
    selection_after: &EditorSelection,
) -> Result<Prepared, Error> {
    if edits.is_empty() {
        return Err(Error::InvalidRange);
    }
    if edits.len() > MAX_EDITS {
        return Err(Error::LimitExceeded);
    }
    let mut previous_end = 0;
    let mut previous_start = None;
    let mut replacement_bytes = 0;
    let mut output = String::with_capacity(text.len());
    let mut ranges = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = usize::try_from(edit.start).map_err(|_| Error::InvalidRange)?;
        let end = usize::try_from(edit.end).map_err(|_| Error::InvalidRange)?;
        if start < previous_end
            || previous_start == Some(start)
            || start > end
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            return Err(Error::InvalidRange);
        }
        if edit.replacement.contains('\0') {
            return Err(Error::InvalidText);
        }
        replacement_bytes += edit.replacement.len();
        let unchanged = &text[previous_end..start];
        if replacement_bytes > MAX_TEXT_BYTES
            || output.len() + unchanged.len() + edit.replacement.len() > MAX_TEXT_BYTES
        {
            return Err(Error::LimitExceeded);
        }
        output.push_str(unchanged);
        output.push_str(&edit.replacement);
        ranges.push((start..end, edit.replacement));
        previous_start = Some(start);
        previous_end = end;
    }
    let tail = &text[previous_end..];
    if output.len() + tail.len() > MAX_TEXT_BYTES {
        return Err(Error::LimitExceeded);
    }
    output.push_str(tail);
    let selection = selection(selection_after, &output)?;
    if output == text {
        ranges.clear();
    }
    Ok(Prepared {
        edits: ranges,
        selection,
    })
}
