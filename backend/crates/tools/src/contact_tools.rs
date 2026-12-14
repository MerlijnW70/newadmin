use std::future::Future;

use clients::{Contact, list_contacts};
use db::Db;
use kernel::{AppResult, Permission, TenantId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::read::ReadQuery;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ClientIdInput {
    pub client_id: Uuid,
}

pub struct ContactsList;

impl ReadQuery for ContactsList {
    const NAME: &'static str = "contacts.list";
    const PERMISSION: Permission = Permission::ClientsRead;
    type Input = ClientIdInput;
    type Output = Vec<Contact>;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: ClientIdInput,
    ) -> impl Future<Output = AppResult<Vec<Contact>>> + Send {
        list_contacts(db, tenant, input.client_id)
    }
}
