use crate::editor_document_assistance;
use gpui_base::input::{DiagnosticSeverity, EditorState, SourceDiagnosticSpan};
use gpuio_protocol::{editor_diagnostic, editor_document::Error};

pub(super) fn admit(
    owner: &mut editor_document_assistance::State,
    editor: &EditorState,
    generation: i64,
    id: i64,
    entries: &[editor_diagnostic::Entry],
) -> Result<Vec<SourceDiagnosticSpan>, Error> {
    let mut spans = Vec::with_capacity(entries.len());
    owner.with_current(generation, id, |current| {
        if current.revision != editor.bridge_revision() {
            return Err(Error::StaleRevision);
        }
        if !current.available {
            return Err(Error::ViewHidden);
        }
        if current.composition.is_some() {
            return Err(Error::Composing);
        }
        for entry in entries {
            let range = (entry.range.start as usize)..(entry.range.end as usize);
            if !editor.bridge_valid_source_range(&range) {
                return Err(Error::InvalidRange);
            }
            let severity = match entry.severity {
                editor_diagnostic::Severity::Hint => DiagnosticSeverity::Hint,
                editor_diagnostic::Severity::Info => DiagnosticSeverity::Info,
                editor_diagnostic::Severity::Warning => DiagnosticSeverity::Warning,
                editor_diagnostic::Severity::Error => DiagnosticSeverity::Error,
            };
            spans.push(SourceDiagnosticSpan { range, severity });
        }
        Ok(())
    })?;
    Ok(spans)
}
