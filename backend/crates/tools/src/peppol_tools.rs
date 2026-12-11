use std::future::Future;

use db::Db;
use kernel::{AppResult, Permission, TenantId};
use peppol::{Transmission, list_transmissions};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::read::ReadQuery;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct DocumentIdInput {
    pub document_id: Uuid,
}

pub struct PeppolTransmissions;

impl ReadQuery for PeppolTransmissions {
    const NAME: &'static str = "peppol.transmissions";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = DocumentIdInput;
    type Output = Vec<Transmission>;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: DocumentIdInput,
    ) -> impl Future<Output = AppResult<Vec<Transmission>>> + Send {
        list_transmissions(db, tenant, input.document_id)
    }
}
