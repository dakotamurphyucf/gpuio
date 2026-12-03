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

    fn editor_assistance_request(
        &mut self,
    ) -> Result<crate::editor_assistance::Request, DecodeError> {
        use crate::editor_assistance::{
            MAX_REPLY_BYTES, MAX_REPLY_RANGES, Mode, Range, Reply, Request,
        };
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
            tag @ (4 | 5) => {
                let view_generation = self.int()?;
                let request_id = self.int()?;
                if view_generation <= 0 || request_id <= 0 {
                    return Err(DecodeError::Malformed);
                }
                if tag == 4 {
                    Request::Cancel(view_generation, request_id)
                } else {
                    let text = self.bounded_text(MAX_REPLY_BYTES)?;
                    if text.contains('\0') {
                        return Err(DecodeError::Malformed);
                    }
                    let count = self.count(MAX_REPLY_RANGES)?;
                    let mut ranges = Vec::with_capacity(count);
                    for _ in 0..count {
                        let start = self.int()?;
                        let end = self.int()?;
                        if start < 0 || start > end || end > MAX_TEXT_BYTES as i64 {
                            return Err(DecodeError::Malformed);
                        }
                        ranges.push(Range { start, end });
                    }
                    Request::Resolve(view_generation, request_id, Reply { text, ranges })
                }
            }
            _ => return Err(DecodeError::Malformed),
        })
    }

    pub(super) fn editor_document_request(&mut self) -> Result<Request, DecodeError> {
        Ok(match self.tag()? {
            0 => {
                let id = self.editor_document_identity()?;
                let text = self.editor_document_text()?;
                let backing = match self.tag()? {
                    0 => Backing::Unbacked,
                    1 => Backing::Version(self.editor_document_identity()?),
                    _ => return Err(DecodeError::Malformed),
                };
                Request::Open(id, text, backing)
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
            _ => return Err(DecodeError::Malformed),
        })
    }
}
