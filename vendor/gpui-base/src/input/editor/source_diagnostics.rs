//! Revision-scoped decoration for original-byte diagnostics supplied by the bridge.
use std::{collections::BTreeMap, ops::Range};

use super::DiagnosticSeverity;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceDiagnosticSpan {
    pub range: Range<usize>,
    pub severity: DiagnosticSeverity,
}

pub(super) struct SourceDiagnostics {
    pub(super) revision: i64,
    pub(super) request: i64,
    entries: Vec<SourceDiagnosticSpan>,
    pub(super) runs: Vec<SourceDiagnosticSpan>,
    pub(super) points: Vec<SourceDiagnosticSpan>,
}

impl SourceDiagnostics {
    pub(super) fn new(revision: i64, request: i64, entries: Vec<SourceDiagnosticSpan>) -> Self {
        let mut points = BTreeMap::<usize, DiagnosticSeverity>::new();
        let mut events = Vec::with_capacity(2 * entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let start = entry.range.start;
            let end = entry.range.end;
            if start == end {
                let point = points.entry(start).or_insert(entry.severity);
                if priority(entry.severity) > priority(*point) {
                    *point = entry.severity;
                }
            } else {
                events.push((start, true, index));
                events.push((end, false, index));
            }
        }
        events.sort_unstable();
        let mut active = BTreeMap::new();
        let mut runs: Vec<SourceDiagnosticSpan> = Vec::new();
        let mut previous = 0;
        for (offset, begins, index) in events {
            if previous < offset {
                if let Some((_, &severity)) = active.last_key_value() {
                    match runs.last_mut() {
                        Some(last) if last.range.end == previous && last.severity == severity => {
                            last.range.end = offset;
                        }
                        _ => runs.push(SourceDiagnosticSpan {
                            range: previous..offset,
                            severity,
                        }),
                    }
                }
            }
            let severity = entries[index].severity;
            let key = (priority(severity), std::cmp::Reverse(index));
            if begins {
                active.insert(key, severity);
            } else {
                active.remove(&key);
            }
            previous = offset;
        }
        Self {
            revision,
            request,
            entries,
            runs,
            points: points
                .into_iter()
                .map(|(point, severity)| SourceDiagnosticSpan {
                    range: point..point,
                    severity,
                })
                .collect(),
        }
    }

    pub(super) fn entry(&self, index: usize) -> Option<&SourceDiagnosticSpan> {
        self.entries.get(index)
    }
}

fn priority(severity: DiagnosticSeverity) -> u8 {
    match severity {
        DiagnosticSeverity::Hint => 0,
        DiagnosticSeverity::Info => 1,
        DiagnosticSeverity::Warning => 2,
        DiagnosticSeverity::Error => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DiagnosticSeverity::{Error, Hint, Info, Warning};

    #[test]
    fn overlay_uses_highest_severity_and_retains_exact_entries() {
        fn span(range: Range<usize>, severity: DiagnosticSeverity) -> SourceDiagnosticSpan {
            SourceDiagnosticSpan { range, severity }
        }
        let entries = vec![
            span(20..30, Info),
            span(2..10, Warning),
            span(8..20, Error),
            span(10..12, Hint),
            span(12..12, Warning),
            span(12..12, Error),
            span(30..30, Info),
            span(30..32, Info),
        ];
        let batch = SourceDiagnostics::new(7, 1, entries.clone());
        assert_eq!(
            batch.runs,
            vec![span(2..8, Warning), span(8..20, Error), span(20..32, Info)]
        );
        assert_eq!(batch.points, vec![span(12..12, Error), span(30..30, Info)]);
        for (index, entry) in entries.iter().enumerate() {
            assert_eq!(batch.entry(index), Some(entry));
        }
    }
}
