use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::mailer::{Delivered, MailError, MailFuture, Mailer, OutgoingMail};
use crate::message::message_id;

#[derive(Default)]
struct State {
    sent: Vec<OutgoingMail>,
    failures: VecDeque<MailError>,
    hanging: bool,
}

#[derive(Default)]
pub struct MemoryMailer {
    state: Mutex<State>,
}

impl MemoryMailer {
    pub fn new() -> MemoryMailer {
        MemoryMailer::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn fail(&self, error: MailError) {
        self.state().failures.push_back(error);
    }

    pub fn hang(&self) {
        self.state().hanging = true;
    }

    pub fn sent(&self) -> Vec<OutgoingMail> {
        self.state().sent.clone()
    }

    fn deliver(&self, mail: &OutgoingMail) -> Option<Result<Delivered, MailError>> {
        let mut state = self.state();
        if state.hanging {
            return None;
        }
        if let Some(error) = state.failures.pop_front() {
            return Some(Err(error));
        }
        let delivered = message_id(mail).map(|message_id| Delivered { message_id });
        if delivered.is_ok() {
            state.sent.push(mail.clone());
        }
        Some(delivered)
    }
}

impl Mailer for MemoryMailer {
    fn send<'a>(&'a self, mail: &'a OutgoingMail) -> MailFuture<'a> {
        let answer = self.deliver(mail);
        Box::pin(async move {
            match answer {
                Some(result) => result,
                None => std::future::pending().await,
            }
        })
    }
}
