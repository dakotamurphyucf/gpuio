//! Bounded assistance custody for one native-owned retained document.
use crate::editor_document_store::ChangeResponse;
use gpuio_protocol::{
    editor_assistance::{self as wire, Context, Mode, Observation, Trigger},
    editor_document::{Error, Response},
};

#[derive(Clone, Copy)]
enum Delivery {
    Unread,
    Read,
    Consumed,
}

struct Latest {
    value: Observation,
    delivery: Delivery,
}

pub(crate) struct State {
    view_generation: i64,
    last_request: i64,
    mode: Mode,
    latest: Option<Latest>,
    waiting: Option<i64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            view_generation: 0,
            last_request: 0,
            mode: Mode::Disabled,
            latest: None,
            waiting: None,
        }
    }
}

impl State {
    pub fn attach(&mut self) {
        // A theoretical counter exhaustion disables assistance on future placements.
        // The retained document and its existing edit/navigation paths still work.
        if self.view_generation >= 0 {
            self.view_generation = self.view_generation.checked_add(1).unwrap_or(-1);
        }
        self.last_request = 0;
    }

    pub fn view_generation(&self) -> i64 {
        self.view_generation
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn enabled(&self) -> bool {
        matches!(self.mode, Mode::Enabled(_))
    }

    pub fn close(&mut self, error: Error) -> Option<ChangeResponse> {
        self.mode = Mode::Disabled;
        self.latest = None;
        self.waiting.take().map(|id| (id, Response::Failed(error)))
    }

    pub fn configure(
        &mut self,
        mode: Mode,
        context: Context,
    ) -> Result<Option<ChangeResponse>, Error> {
        if self.mode == mode {
            return Ok(self.observe(context));
        }
        match mode {
            Mode::Disabled => Ok(self.close(Error::AssistanceDisabled)),
            Mode::Enabled(_) => {
                self.check_capacity()?;
                self.mode = mode;
                self.emit(Trigger::Initial, context)
            }
        }
    }

    fn check_capacity(&self) -> Result<(), Error> {
        if self.view_generation <= 0 || self.last_request == i64::MAX {
            return Err(Error::LimitExceeded);
        }
        Ok(())
    }

    pub fn emit(
        &mut self,
        trigger: Trigger,
        context: Context,
    ) -> Result<Option<ChangeResponse>, Error> {
        let Mode::Enabled(caller_generation) = self.mode else {
            return Err(Error::AssistanceDisabled);
        };
        self.check_capacity()?;
        self.last_request += 1;
        self.latest = Some(Latest {
            value: Observation {
                request_id: self.last_request,
                view_generation: self.view_generation,
                caller_generation,
                context,
                trigger,
            },
            delivery: Delivery::Unread,
        });
        Ok(self.waiting.take().map(|id| (id, self.take_observation())))
    }

    // The last emitted context survives successful completion/cancellation so
    // unrelated redraws do not restart a producer.
    pub fn observe(&mut self, context: Context) -> Option<ChangeResponse> {
        let previous = &self.latest.as_ref()?.value.context;
        let trigger = if previous.revision != context.revision {
            Trigger::SourceChanged
        } else if previous.focused != context.focused
            || previous.available != context.available
            || previous.composition != context.composition
        {
            Trigger::EligibilityChanged
        } else if previous.selection != context.selection {
            Trigger::SelectionChanged
        } else {
            return None;
        };
        match self.emit(trigger, context) {
            Ok(progress) => progress,
            Err(error) => self.close(error),
        }
    }

    fn take_observation(&mut self) -> Response {
        let latest = self.latest.as_mut().expect("unread observation");
        latest.delivery = Delivery::Read;
        Response::Assistance(wire::Response::Observed(latest.value.clone()))
    }

    pub fn await_trigger(&mut self, id: i64) -> Result<Option<Response>, Error> {
        if !self.enabled() {
            return Err(Error::AssistanceDisabled);
        }
        if self.waiting.is_some() {
            return Err(Error::Busy);
        }
        if matches!(
            self.latest,
            Some(Latest {
                delivery: Delivery::Unread,
                ..
            })
        ) {
            Ok(Some(self.take_observation()))
        } else {
            self.waiting = Some(id);
            Ok(None)
        }
    }

    pub fn cancel_wait(&mut self, id: i64) -> Option<ChangeResponse> {
        if self.waiting != Some(id) {
            return None;
        }
        self.waiting = None;
        Some((id, Response::Assistance(wire::Response::WaitCancelled)))
    }

    pub fn pointer_byte(&self) -> Option<i64> {
        match self.latest.as_ref()?.value.trigger {
            Trigger::AtPointer(byte) => Some(byte),
            _ => None,
        }
    }

    pub fn is_current(&self, generation: i64, request: i64, context: &Context) -> bool {
        self.latest.as_ref().is_some_and(|latest| {
            latest.value.view_generation == generation
                && latest.value.request_id == request
                && &latest.value.context == context
        })
    }

    pub fn with_current(
        &mut self,
        view_generation: i64,
        request_id: i64,
        validate: impl FnOnce(&Context) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let current = self
            .latest
            .as_mut()
            .filter(|latest| {
                !matches!(latest.delivery, Delivery::Consumed)
                    && latest.value.view_generation == view_generation
                    && latest.value.request_id == request_id
            })
            .ok_or(Error::StaleRequest)?;
        validate(&current.value.context)?;
        current.delivery = Delivery::Consumed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpuio_protocol::v1::EditorSelection;

    fn context(head: i64, focused: bool) -> Context {
        Context {
            revision: 7,
            selection: EditorSelection { anchor: 0, head },
            composition: None,
            focused,
            available: true,
        }
    }

    #[test]
    fn coalescing_cancellation_and_eligibility_keep_the_exact_request() {
        let mut state = State::default();
        state.attach();
        state
            .configure(Mode::Enabled(Some(1)), context(0, true))
            .unwrap();
        let mut latest = 0;
        for head in 1..=1024 {
            assert_eq!(state.observe(context(head, true)), None);
            latest = head;
        }
        let Response::Assistance(wire::Response::Observed(observation)) =
            state.await_trigger(101).unwrap().unwrap()
        else {
            panic!("expected a single coalesced observation")
        };
        assert_eq!(observation.context.selection.head, latest);
        assert_eq!(observation.request_id, 1025);
        assert_eq!(state.await_trigger(102), Ok(None));
        assert_eq!(state.await_trigger(103), Err(Error::Busy));
        assert_eq!(state.cancel_wait(101), None);
        assert_eq!(
            state.cancel_wait(102),
            Some((102, Response::Assistance(wire::Response::WaitCancelled)))
        );
        assert_eq!(state.await_trigger(103), Ok(None));
        assert_eq!(state.cancel_wait(102), None);
        let Some((103, Response::Assistance(wire::Response::Observed(blurred)))) =
            state.observe(context(latest, false))
        else {
            panic!("replacement waiter missed eligibility change")
        };
        assert_eq!(blurred.context.revision, observation.context.revision);
        assert_eq!(blurred.trigger, Trigger::EligibilityChanged);
        assert_eq!(
            state.with_current(observation.view_generation, observation.request_id, |_| Ok(
                ()
            )),
            Err(Error::StaleRequest)
        );
        let admission = |state: &mut State| {
            state.with_current(blurred.view_generation, blurred.request_id, |_| Ok(()))
        };
        assert_eq!(admission(&mut state), Ok(()));
        assert_eq!(admission(&mut state), Err(Error::StaleRequest));
        assert_eq!(state.observe(blurred.context), None);
        assert_eq!(state.await_trigger(104), Ok(None));
        assert_eq!(
            state.close(Error::StaleView),
            Some((104, Response::Failed(Error::StaleView)))
        );
    }
}
