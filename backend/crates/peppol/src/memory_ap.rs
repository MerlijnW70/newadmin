use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::access_point::{AccessPoint, ApError, ApFuture, Envelope, Reachability, Receipt};
use crate::participant::ParticipantId;

#[derive(Default)]
struct State {
    registered: BTreeMap<ParticipantId, Vec<String>>,
    sent: Vec<Envelope>,
    lookup_failures: VecDeque<ApError>,
    send_failures: VecDeque<ApError>,
    hanging: bool,
}

#[derive(Default)]
pub struct MemoryAccessPoint {
    state: Mutex<State>,
}

impl MemoryAccessPoint {
    pub fn new() -> MemoryAccessPoint {
        MemoryAccessPoint::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn register(&self, participant: &ParticipantId, document_types: &[&str]) {
        let types = document_types.iter().map(|kind| kind.to_string()).collect();
        self.state().registered.insert(participant.clone(), types);
    }

    pub fn fail_lookup(&self, error: ApError) {
        self.state().lookup_failures.push_back(error);
    }

    pub fn fail_send(&self, error: ApError) {
        self.state().send_failures.push_back(error);
    }

    pub fn hang_lookups(&self) {
        self.state().hanging = true;
    }

    pub fn sent(&self) -> Vec<Envelope> {
        self.state().sent.clone()
    }

    fn answer(&self, participant: &ParticipantId) -> Option<Result<Reachability, ApError>> {
        let mut state = self.state();
        if state.hanging {
            return None;
        }
        if let Some(error) = state.lookup_failures.pop_front() {
            return Some(Err(error));
        }
        let types = state.registered.get(participant).cloned();
        Some(Ok(types
            .map_or(Reachability::NotRegistered, |document_types| {
                Reachability::Reachable { document_types }
            })))
    }

    fn deliver(&self, envelope: &Envelope) -> Result<Receipt, ApError> {
        let mut state = self.state();
        if let Some(error) = state.send_failures.pop_front() {
            return Err(error);
        }
        state.sent.push(envelope.clone());
        let message_id = format!("memory-{}", envelope.transmission_id);
        Ok(Receipt { message_id })
    }
}

impl AccessPoint for MemoryAccessPoint {
    fn lookup<'a>(&'a self, participant: &'a ParticipantId) -> ApFuture<'a, Reachability> {
        let answer = self.answer(participant);
        Box::pin(async move {
            match answer {
                Some(result) => result,
                None => std::future::pending().await,
            }
        })
    }

    fn send<'a>(&'a self, envelope: &'a Envelope) -> ApFuture<'a, Receipt> {
        let result = self.deliver(envelope);
        Box::pin(async move { result })
    }
}
