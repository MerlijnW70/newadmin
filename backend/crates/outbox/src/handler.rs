use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use commands::SubjectType;
use kernel::TenantId;
use serde_json::Value;
use sqlx::types::Uuid;

pub type HandlerFuture<'a> = Pin<Box<dyn Future<Output = Result<(), HandlerError>> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HandlerError {
    #[error("retryable: {0}")]
    Retryable(String),
    #[error("permanent: {0}")]
    Permanent(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutboxEvent {
    pub id: Uuid,
    pub tenant: TenantId,
    pub topic: String,
    pub subject: Option<(SubjectType, Uuid)>,
    pub payload: Value,
    pub created_at: String,
}

pub trait Handler: Send + Sync {
    fn name(&self) -> &'static str;
    fn topics(&self) -> &'static [&'static str];
    fn handle<'a>(&'a self, event: &'a OutboxEvent) -> HandlerFuture<'a>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("handler name {0:?} is registered twice")]
    DuplicateName(&'static str),
}

#[derive(Clone, Default)]
pub struct Registry {
    handlers: Vec<Arc<dyn Handler>>,
}

impl Registry {
    pub fn new(handlers: Vec<Arc<dyn Handler>>) -> Result<Registry, RegistryError> {
        let mut names = BTreeSet::new();
        for handler in &handlers {
            if !names.insert(handler.name()) {
                return Err(RegistryError::DuplicateName(handler.name()));
            }
        }
        Ok(Registry { handlers })
    }

    pub fn empty() -> Registry {
        Registry::default()
    }

    pub fn names_for(&self, topic: &str) -> Vec<&'static str> {
        self.handlers
            .iter()
            .filter(|handler| handler.topics().contains(&topic))
            .map(|handler| handler.name())
            .collect()
    }

    pub fn get(&self, name: &str) -> Option<&Arc<dyn Handler>> {
        self.handlers.iter().find(|handler| handler.name() == name)
    }

    pub fn len(&self) -> usize {
        self.handlers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.handlers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Named(&'static str, &'static [&'static str]);

    impl Handler for Named {
        fn name(&self) -> &'static str {
            self.0
        }

        fn topics(&self) -> &'static [&'static str] {
            self.1
        }

        fn handle<'a>(&'a self, _event: &'a OutboxEvent) -> HandlerFuture<'a> {
            Box::pin(async { Err(HandlerError::Permanent("unused".into())) })
        }
    }

    fn named(name: &'static str, topics: &'static [&'static str]) -> Arc<dyn Handler> {
        Arc::new(Named(name, topics))
    }

    #[test]
    fn r4_registry_names_must_be_unique() {
        let duplicate = vec![named("same", &["a.x"]), named("same", &["b.x"])];
        let error = Registry::new(duplicate).err();
        assert_eq!(error, Some(RegistryError::DuplicateName("same")));
        assert_eq!(
            error.map(|error| error.to_string()).as_deref(),
            Some("handler name \"same\" is registered twice")
        );
        let reg = Registry::new(vec![named("one", &["a.x", "c.x"]), named("two", &["c.x"])]);
        let reg = reg.unwrap();
        assert_eq!((reg.len(), reg.is_empty()), (2, false));
        assert_eq!(reg.names_for("a.x"), ["one"]);
        assert_eq!(reg.names_for("c.x"), ["one", "two"]);
        assert!(reg.names_for("b.x").is_empty());
        assert_eq!(reg.get("two").map(|handler| handler.name()), Some("two"));
        assert!(reg.get("other").is_none());
        assert_eq!(
            (Registry::empty().len(), Registry::empty().is_empty()),
            (0, true)
        );
    }

    #[test]
    fn r4_handler_errors_name_their_kind() {
        assert_eq!(
            HandlerError::Retryable("busy".into()).to_string(),
            "retryable: busy"
        );
        assert_eq!(
            HandlerError::Permanent("no".into()).to_string(),
            "permanent: no"
        );
    }
}
