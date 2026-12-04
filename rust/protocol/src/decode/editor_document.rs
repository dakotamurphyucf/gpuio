use super::{DecodeError, Decoder};
use crate::{editor_document::*, v1::MAX_TEXT_BYTES};

impl Decoder<'_> {
    fn editor_document_identity(&mut self) -> Result<String, DecodeError> {
        let text = self.bounded_text(MAX_IDENTITY_BYTES)?;
        if text.is_empty() || text.contains('\0') {
            return Err(DecodeError::Malformed);
        }
        Ok(text)
    }

    fn editor_document_text(&mut self) -> Result<String, DecodeError> {
        let text = self.text()?;
        if text.contains('\0') {
            return Err(DecodeError::Malformed);
        }
        Ok(text)
    }

    pub(super) fn editor_document_handle(&mut self) -> Result<Handle, DecodeError> {
        let id = self.editor_document_identity()?;
        let incarnation = self.int()?;
        if incarnation <= 0 {
            return Err(DecodeError::Malformed);
        }
        Ok(Handle { id, incarnation })
    }

    fn editor_document_guard(&mut self) -> Result<Guard, DecodeError> {
        let document = self.editor_document_handle()?;
        let revision = self.int()?;
        let checkpoint = self.int()?;
        if revision < 0 || checkpoint < 0 {
            return Err(DecodeError::Malformed);
        }
        Ok(Guard {
            document,
            revision,
            checkpoint,
        })
    }

    fn editor_document_target(&mut self) -> Result<Target, DecodeError> {
        let document = self.editor_document_handle()?;
        let attachment = Attachment {
            window: self.window()?,
            node: self.node()?,
        };
        let revision = self.int()?;
        if revision < 0 {
            return Err(DecodeError::Malformed);
        }
        Ok(Target {
            document,
            attachment,
            revision,
        })
    }

    fn editor_document_edits(&mut self) -> Result<Vec<Edit>, DecodeError> {
        let count = self.count(MAX_EDITS)?;
        if count == 0 {
            return Err(DecodeError::Malformed);
        }
        let mut edits = Vec::<Edit>::with_capacity(count);
        let mut remaining = MAX_TEXT_BYTES;
        for _ in 0..count {
            let start = self.int()?;
            let end = self.int()?;
            if start < 0
                || start > end
                || end > MAX_TEXT_BYTES as i64
                || edits
                    .last()
                    .is_some_and(|previous| start < previous.end || start == previous.start)
            {
                return Err(DecodeError::Malformed);
            }
            let replacement = self.bounded_text(remaining)?;
            if replacement.contains('\0') {
                return Err(DecodeError::Malformed);
            }
            remaining -= replacement.len();
            edits.push(Edit {
                start,
                end,
                replacement,
            });
        }
        Ok(edits)
    }

    fn editor_document_highlight_spans(&mut self) -> Result<Vec<HighlightSpan>, DecodeError> {
        let count = self.count(MAX_HIGHLIGHT_SPANS)?;
        let mut spans = Vec::with_capacity(count);
        let mut previous_end = 0;
        for _ in 0..count {
            let start = self.int()?;
            let end = self.int()?;
            let foreground = self.int()?;
            if start < previous_end
                || start >= end
                || end > MAX_TEXT_BYTES as i64
                || !(0..=0xff_ffff).contains(&foreground)
            {
                return Err(DecodeError::Malformed);
            }
            spans.push(HighlightSpan {
                start,
                end,
                foreground,
            });
            previous_end = end;
        }
        Ok(spans)
    }

    fn editor_source_range(&mut self) -> Result<crate::editor_assistance::Range, DecodeError> {
        let start = self.int()?;
        let end = self.int()?;
        if start < 0 || start > end || end > MAX_TEXT_BYTES as i64 {
            return Err(DecodeError::Malformed);
        }
        Ok(crate::editor_assistance::Range { start, end })
    }

    fn editor_anchor_query(&mut self) -> Result<crate::editor_anchor::Query, DecodeError> {
        use crate::editor_anchor::{Query, Scope, Target};
        let scope = match self.tag()? {
            0 => Scope::Placement(
                Attachment {
                    window: self.window()?,
                    node: self.node()?,
                },
                self.int()?,
            ),
            1 => {
                let generation = self.int()?;
                if generation <= 0 {
                    return Err(DecodeError::Malformed);
                }
                Scope::Assistance(generation, self.int()?)
            }
            _ => return Err(DecodeError::Malformed),
        };
        if scope.revision() < 0 {
            return Err(DecodeError::Malformed);
        }
        let target = match self.tag()? {
            0 => Target::Caret,
            1 => Target::Range(self.editor_source_range()?),
            2 => {
                let request = self.int()?;
                let index = self.int()?;
                if request <= 0
                    || !(0..crate::editor_diagnostic::MAX_ENTRIES as i64).contains(&index)
                {
                    return Err(DecodeError::Malformed);
                }
                Target::Diagnostic(request, index, self.editor_source_range()?)
            }
            _ => return Err(DecodeError::Malformed),
        };
        Ok(Query { scope, target })
    }

    fn editor_anchor_request(&mut self) -> Result<crate::editor_anchor::Request, DecodeError> {
        use crate::editor_anchor::{Observation, Request, Unavailable};
        use crate::editor_geometry::Snapshot;
        Ok(match self.tag()? {
            0 => Request::Read(self.editor_anchor_query()?),
            1 => {
                let query = self.editor_anchor_query()?;
                let after = match self.tag()? {
                    0 => Observation::Visible(
                        self.editor_source_range()?,
                        Snapshot {
                            revision: self.int()?,
                            x: self.float()?,
                            y: self.float()?,
                            width: self.float()?,
                            height: self.float()?,
                        },
                    ),
                    1 => Observation::Unavailable(match self.tag()? {
                        0 => Unavailable::Hidden,
                        1 => Unavailable::Disabled,
                        2 => Unavailable::Unfocused,
                        3 => Unavailable::Composing,
                        4 => Unavailable::Unpainted,
                        5 => Unavailable::Clipped,
                        _ => return Err(DecodeError::Malformed),
                    }),
                    _ => return Err(DecodeError::Malformed),
                };
                if !after.is_valid_for(query) {
                    return Err(DecodeError::Malformed);
                }
                Request::AwaitChange(query, after)
            }
            2 => Request::CancelWait,
            _ => return Err(DecodeError::Malformed),
        })
    }

    fn editor_diagnostics(&mut self) -> Result<Vec<crate::editor_diagnostic::Entry>, DecodeError> {
        use crate::editor_diagnostic::{
            Entry, MAX_BATCH_BYTES, MAX_ENTRIES, MAX_MESSAGE_BYTES, Severity,
        };
        let count = self.count(MAX_ENTRIES)?;
        let mut entries = Vec::with_capacity(count);
        let mut remaining = MAX_BATCH_BYTES;
        for _ in 0..count {
            let severity = match self.tag()? {
                0 => Severity::Hint,
                1 => Severity::Info,
                2 => Severity::Warning,
                3 => Severity::Error,
                _ => return Err(DecodeError::Malformed),
            };
            let range = self.editor_source_range()?;
            let message = self.bounded_text(remaining.min(MAX_MESSAGE_BYTES))?;
            if message.is_empty() || message.contains('\0') {
                return Err(DecodeError::Malformed);
            }
            remaining -= message.len();
            entries.push(Entry {
                severity,
                range,
                message,
            });
        }
        Ok(entries)
    }

    fn editor_completion_line(&mut self, limit: usize) -> Result<String, DecodeError> {
        let text = self.bounded_text(limit)?;
        if text.is_empty() || text.bytes().any(|byte| byte < 32) {
            return Err(DecodeError::Malformed);
        }
        Ok(text)
    }

    fn editor_completions(
        &mut self,
        described: bool,
    ) -> Result<Vec<crate::editor_completion::DescribedCandidate>, DecodeError> {
        use crate::editor_completion::{
            Candidate, DescribedCandidate, MAX_CANDIDATES, MAX_DETAIL_BYTES, MAX_LABEL_BYTES,
            MAX_PAYLOAD_BYTES, MAX_REPLACEMENT_BYTES,
        };
        let count = self.count(MAX_CANDIDATES)?;
        if count == 0 {
            return Err(DecodeError::Malformed);
        }
        let mut candidates = Vec::with_capacity(count);
        let mut remaining = MAX_PAYLOAD_BYTES;
        for _ in 0..count {
            let label = self.editor_completion_line(remaining.min(MAX_LABEL_BYTES))?;
            remaining -= label.len();
            let range = self.editor_source_range()?;
            let replacement = self.bounded_text(remaining.min(MAX_REPLACEMENT_BYTES))?;
            if replacement.contains('\0') {
                return Err(DecodeError::Malformed);
            }
            remaining -= replacement.len();
            let candidate = Candidate {
                label,
                edit: Edit {
                    start: range.start,
                    end: range.end,
                    replacement,
                },
                selection: self.editor_selection()?,
            };
            let detail = if described {
                self.option(|decoder| {
                    decoder.editor_completion_line(remaining.min(MAX_DETAIL_BYTES))
                })?
            } else {
                None
            };
            remaining -= detail.as_ref().map_or(0, String::len);
            candidates.push(DescribedCandidate { candidate, detail });
        }
        Ok(candidates)
    }

    fn editor_information_text(&mut self, limit: usize) -> Result<String, DecodeError> {
        let text = self.bounded_text(limit)?;
        if text.is_empty() || text.contains('\0') {
            return Err(DecodeError::Malformed);
        }
        Ok(text)
    }

    fn editor_information(&mut self) -> Result<crate::editor_information::Content, DecodeError> {
        use crate::editor_information::{
            Content, MAX_DOCUMENTATION_BYTES, MAX_HOVER_BYTES, MAX_HOVER_SPANS, MAX_LABEL_BYTES,
            MAX_PARAMETERS, MAX_PAYLOAD_BYTES, MAX_SIGNATURES, MAX_STYLED_HOVER_BYTES, Parameter,
            Signature, Signatures,
        };
        let signatures = match self.tag()? {
            0 => {
                return Ok(Content::Hover(
                    self.editor_information_text(MAX_HOVER_BYTES)?,
                ));
            }
            1 => self.count(MAX_SIGNATURES)?,
            2 => {
                let content =
                    self.text_content_with_limits(MAX_STYLED_HOVER_BYTES, MAX_HOVER_SPANS)?;
                if content.text.is_empty() || content.text.contains('\0') {
                    return Err(DecodeError::Malformed);
                }
                return Ok(Content::StyledHover(content));
            }
            _ => return Err(DecodeError::Malformed),
        };
        let mut remaining = MAX_PAYLOAD_BYTES;
        let mut values = Vec::with_capacity(signatures);
        for _ in 0..signatures {
            let label = self.editor_information_text(remaining.min(MAX_LABEL_BYTES))?;
            if label.bytes().any(|byte| byte < 32) {
                return Err(DecodeError::Malformed);
            }
            remaining -= label.len();
            let count = self.count(MAX_PARAMETERS)?;
            let mut parameters = Vec::with_capacity(count);
            let mut previous = 0;
            for _ in 0..count {
                let start = self.int()?;
                let end = self.int()?;
                if start < previous
                    || start >= end
                    || end > label.len() as i64
                    || !label.is_char_boundary(start as usize)
                    || !label.is_char_boundary(end as usize)
                {
                    return Err(DecodeError::Malformed);
                }
                parameters.push(Parameter { start, end });
                previous = end;
            }
            let documentation = self.option(|decoder| {
                decoder.editor_information_text(remaining.min(MAX_DOCUMENTATION_BYTES))
            })?;
            remaining -= documentation.as_ref().map_or(0, String::len);
            values.push(Signature {
                label,
                parameters,
                documentation,
            });
        }
        let active_signature = self.int()?;
        let active_parameter = self.option(Self::int)?;
        let signature = values
            .get(active_signature as usize)
            .ok_or(DecodeError::Malformed)?;
        if active_parameter
            .is_some_and(|index| index < 0 || index as usize >= signature.parameters.len())
        {
            return Err(DecodeError::Malformed);
        }
        Ok(Content::SignatureHelp(Signatures {
            signatures: values,
            active_signature,
            active_parameter,
        }))
    }

    fn editor_assistance_request(
        &mut self,
    ) -> Result<crate::editor_assistance::Request, DecodeError> {
        use crate::editor_assistance::{MAX_REPLY_BYTES, MAX_REPLY_RANGES, Mode, Reply, Request};
        Ok(match self.tag()? {
            0 => {
                let mode = match self.tag()? {
                    0 => Mode::Disabled,
                    1 => Mode::Enabled(self.option(|decoder| {
                        let generation = decoder.int()?;
                        if generation < 0 {
                            return Err(DecodeError::Malformed);
                        }
                        Ok(generation)
                    })?),
                    _ => return Err(DecodeError::Malformed),
                };
                Request::Configure(mode)
            }
            1 => Request::Trigger,
            2 => Request::Await,
            3 => Request::CancelWait,
            tag @ (4..=10 | 12..=14) => {
                let view_generation = self.int()?;
                let request_id = self.int()?;
                if view_generation <= 0 || request_id <= 0 {
                    return Err(DecodeError::Malformed);
                }
                match tag {
                    4 => Request::Cancel(view_generation, request_id),
                    5 => {
                        let text = self.bounded_text(MAX_REPLY_BYTES)?;
                        if text.contains('\0') {
                            return Err(DecodeError::Malformed);
                        }
                        let count = self.count(MAX_REPLY_RANGES)?;
                        let mut ranges = Vec::with_capacity(count);
                        for _ in 0..count {
                            ranges.push(self.editor_source_range()?);
                        }
                        Request::Resolve(view_generation, request_id, Reply { text, ranges })
                    }
                    6 => Request::PublishDiagnostics(
                        view_generation,
                        request_id,
                        self.editor_diagnostics()?,
                    ),
                    7 => Request::PresentCompletion(
                        view_generation,
                        request_id,
                        self.editor_completions(false)?
                            .into_iter()
                            .map(|described| described.candidate)
                            .collect(),
                    ),
                    8 => Request::DismissCompletion(view_generation, request_id),
                    9 => Request::PresentInformation(
                        view_generation,
                        request_id,
                        self.option(Self::editor_source_range)?,
                        self.editor_information()?,
                    ),
                    10 => Request::DismissInformation(view_generation, request_id),
                    12 => Request::PresentDescribedCompletion(
                        view_generation,
                        request_id,
                        self.editor_completions(true)?,
                    ),
                    13 => Request::PresentCompletionWithEditorStrip(
                        view_generation,
                        request_id,
                        self.editor_completions(true)?,
                    ),
                    14 => {
                        use crate::editor_completion::{Appearance, Placement};
                        let placement = match self.tag()? {
                            0 => Placement::Caret,
                            1 => Placement::CaretOrEditorStrip,
                            _ => return Err(DecodeError::Malformed),
                        };
                        let appearance = Appearance {
                            choice: self.choice_appearance()?,
                            label: self.bounded_text(256)?,
                            inset: self.float()?,
                            max_height: self.float()?,
                            heading_style: self.list(8, Self::style)?,
                            detail_style: self.list(8, Self::style)?,
                            heading_icon: self.option(Self::resource)?,
                        };
                        if !appearance.valid() {
                            return Err(DecodeError::Malformed);
                        }
                        Request::PresentStyledCompletion(
                            view_generation,
                            request_id,
                            placement,
                            appearance,
                            self.editor_completions(true)?,
                        )
                    }
                    _ => unreachable!(),
                }
            }
            11 => Request::TriggerAtPointer,
            _ => return Err(DecodeError::Malformed),
        })
    }

    pub(super) fn editor_document_request(&mut self) -> Result<Request, DecodeError> {
        Ok(match self.tag()? {
            tag @ (0 | 13) => {
                let id = self.editor_document_identity()?;
                let text = self.editor_document_text()?;
                let backing = match self.tag()? {
                    0 => Backing::Unbacked,
                    1 => Backing::Version(self.editor_document_identity()?),
                    _ => return Err(DecodeError::Malformed),
                };
                if tag == 13 {
                    Request::OpenWithLexical(
                        id,
                        text,
                        backing,
                        self.editor_document_highlight_spans()?,
                    )
                } else {
                    Request::Open(id, text, backing)
                }
            }
            1 => Request::Read(self.editor_document_handle()?),
            2 => Request::PrepareSave(self.editor_document_handle()?),
            3 => {
                let handle = self.editor_document_handle()?;
                let sequence = self.int()?;
                if sequence <= 0 {
                    return Err(DecodeError::Malformed);
                }
                let outcome = match self.tag()? {
                    0 => SaveOutcome::Persisted(self.editor_document_identity()?),
                    1 => SaveOutcome::Conflict,
                    2 => SaveOutcome::Failed,
                    _ => return Err(DecodeError::Malformed),
                };
                Request::AcknowledgeSave(handle, sequence, outcome)
            }
            4 => {
                let guard = self.editor_document_guard()?;
                let policy = match self.tag()? {
                    0 => ReloadPolicy::IfClean,
                    1 => ReloadPolicy::DiscardLocal,
                    _ => return Err(DecodeError::Malformed),
                };
                Request::Reload(
                    guard,
                    policy,
                    self.editor_document_text()?,
                    self.editor_document_identity()?,
                )
            }
            5 => {
                let guard = self.editor_document_guard()?;
                let policy = match self.tag()? {
                    0 => ClosePolicy::RequireClean,
                    1 => ClosePolicy::Discard,
                    2 => ClosePolicy::Recover,
                    _ => return Err(DecodeError::Malformed),
                };
                Request::Close(guard, policy)
            }
            6 => Request::Edit(
                self.editor_document_target()?,
                self.editor_document_edits()?,
                self.editor_selection()?,
            ),
            7 => {
                let target = self.editor_document_target()?;
                let navigation = match self.tag()? {
                    0 => Navigation::Select,
                    1 => Navigation::Reveal,
                    _ => return Err(DecodeError::Malformed),
                };
                Request::Navigate(target, navigation, self.editor_selection()?)
            }
            8 => {
                let handle = self.editor_document_handle()?;
                let after = self.int()?;
                if after < 0 {
                    return Err(DecodeError::Malformed);
                }
                Request::AwaitChanges(handle, after)
            }
            9 => Request::CancelChanges,
            10 => {
                let target = self.editor_document_target()?;
                let layer = match self.tag()? {
                    0 => HighlightLayer::Lexical,
                    1 => HighlightLayer::Semantic,
                    _ => return Err(DecodeError::Malformed),
                };
                Request::SetHighlights(target, layer, self.editor_document_highlight_spans()?)
            }
            11 => Request::Assistance(
                self.editor_document_handle()?,
                self.editor_assistance_request()?,
            ),
            12 => Request::Anchor(
                self.editor_document_handle()?,
                self.editor_anchor_request()?,
            ),
            _ => return Err(DecodeError::Malformed),
        })
    }
}
