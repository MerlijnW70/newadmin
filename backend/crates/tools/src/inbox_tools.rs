use std::future::Future;

use db::Db;
use inbox::{InboxDocument, InboxPage, InboxQuery, InboxStatus, get_inbox_document, list_inbox};
use kernel::{AppResult, Permission, TenantId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::read::{IdInput, ReadQuery};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InboxListInput {
    pub status: Option<InboxStatus>,
}

pub struct InboxList;
pub struct InboxGet;

impl ReadQuery for InboxList {
    const NAME: &'static str = "inbox.list";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = InboxListInput;
    type Output = InboxPage;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: InboxListInput,
    ) -> impl Future<Output = AppResult<InboxPage>> + Send {
        let query = InboxQuery {
            status: input.status,
            ..InboxQuery::default()
        };
        list_inbox(db, tenant, query)
    }
}

impl ReadQuery for InboxGet {
    const NAME: &'static str = "inbox.get";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = IdInput;
    type Output = InboxDocument;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: IdInput,
    ) -> impl Future<Output = AppResult<InboxDocument>> + Send {
        get_inbox_document(db, tenant, input.id)
    }
}
