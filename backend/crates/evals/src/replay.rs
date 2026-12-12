use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use ai::provider::Completion;
use ai::{MessagesRequest, MessagesResponse, Mode, Provider};
use kernel::AppError;

pub const REPLAY_MODEL: &str = "replay";

#[derive(Debug, Default)]
struct State {
    queue: VecDeque<MessagesResponse>,
    requests: Vec<MessagesRequest>,
    exhausted: bool,
}

#[derive(Debug)]
pub struct ReplayProvider {
    case: String,
    total: usize,
    state: Mutex<State>,
}

pub fn exhausted(case: &str, total: usize) -> String {
    format!("case {case}: the replay ran out of responses after {total} recorded responses")
}

pub fn unused(case: &str, used: usize, total: usize) -> String {
    format!("case {case}: the replay used {used} of {total} recorded responses")
}

impl ReplayProvider {
    pub fn new(case: &str, responses: Vec<MessagesResponse>) -> ReplayProvider {
        ReplayProvider {
            case: case.to_string(),
            total: responses.len(),
            state: Mutex::new(State {
                queue: responses.into(),
                ..State::default()
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn requests(&self) -> Vec<MessagesRequest> {
        self.state().requests.clone()
    }

    pub fn used(&self) -> usize {
        self.total - self.state().queue.len()
    }

    pub fn check(&self) -> Result<(), String> {
        let state = self.state();
        if state.exhausted {
            return Err(exhausted(&self.case, self.total));
        }
        let used = self.total - state.queue.len();
        if used < self.total {
            return Err(unused(&self.case, used, self.total));
        }
        Ok(())
    }
}

impl Provider for ReplayProvider {
    fn mode(&self) -> Mode {
        Mode::Live
    }

    fn model(&self) -> &str {
        REPLAY_MODEL
    }

    fn complete<'a>(&'a self, request: &'a MessagesRequest) -> Completion<'a> {
        let mut state = self.state();
        state.requests.push(request.clone());
        let next = match state.queue.pop_front() {
            Some(response) => Ok(response),
            None => {
                state.exhausted = true;
                Err(AppError::Internal(exhausted(&self.case, self.total)))
            }
        };
        Box::pin(async move { next })
    }
}
