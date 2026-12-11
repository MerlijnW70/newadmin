use std::future::Future;
use std::marker::PhantomData;

use clients::{Client, ClientPage, ListQuery, get_client, list_clients};
use commands::{Batch, PERMISSION_DENIED};
use db::Db;
use documents::{Document, DocumentPage, DocumentQuery, get_document, list_documents};
use kernel::{AppError, AppResult, Permission, TenantId, role_allows};
use payments::{
    DocumentPayments, ReceivablesPage, ReceivablesQuery, document_payments, receivables,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dispatch::{Call, output, parse, write_tool_required};
use crate::registry::{Effect, Tool};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct IdInput {
    pub id: Uuid,
}

pub trait ReadQuery {
    const NAME: &'static str;
    const PERMISSION: Permission;
    type Input: DeserializeOwned + ToSchema + Send;
    type Output: Serialize;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: Self::Input,
    ) -> impl Future<Output = AppResult<Self::Output>> + Send;
}

pub struct ClientsList;
pub struct ClientsGet;
pub struct DocumentsList;
pub struct DocumentsGet;
pub struct PaymentsList;
pub struct ReceivablesList;

impl ReadQuery for ClientsList {
    const NAME: &'static str = "clients.list";
    const PERMISSION: Permission = Permission::ClientsRead;
    type Input = ListQuery;
    type Output = ClientPage;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: ListQuery,
    ) -> impl Future<Output = AppResult<ClientPage>> + Send {
        list_clients(db, tenant, input)
    }
}

impl ReadQuery for ClientsGet {
    const NAME: &'static str = "clients.get";
    const PERMISSION: Permission = Permission::ClientsRead;
    type Input = IdInput;
    type Output = Client;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: IdInput,
    ) -> impl Future<Output = AppResult<Client>> + Send {
        get_client(db, tenant, input.id)
    }
}

impl ReadQuery for DocumentsList {
    const NAME: &'static str = "documents.list";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = DocumentQuery;
    type Output = DocumentPage;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: DocumentQuery,
    ) -> impl Future<Output = AppResult<DocumentPage>> + Send {
        list_documents(db, tenant, input)
    }
}

impl ReadQuery for DocumentsGet {
    const NAME: &'static str = "documents.get";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = IdInput;
    type Output = Document;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: IdInput,
    ) -> impl Future<Output = AppResult<Document>> + Send {
        get_document(db, tenant, input.id)
    }
}

impl ReadQuery for PaymentsList {
    const NAME: &'static str = "payments.list";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = IdInput;
    type Output = DocumentPayments;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: IdInput,
    ) -> impl Future<Output = AppResult<DocumentPayments>> + Send {
        document_payments(db, tenant, input.id)
    }
}

impl ReadQuery for ReceivablesList {
    const NAME: &'static str = "receivables.list";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = ReceivablesQuery;
    type Output = ReceivablesPage;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: ReceivablesQuery,
    ) -> impl Future<Output = AppResult<ReceivablesPage>> + Send {
        receivables(db, tenant, input)
    }
}

pub struct Read<R>(PhantomData<R>);

impl<R: ReadQuery> Tool for Read<R> {
    const NAME: &'static str = R::NAME;
    const PERMISSION: Permission = R::PERMISSION;
    const EFFECT: Effect = Effect::Read;
    type Input = R::Input;

    async fn call(call: Call<'_>, input: Value) -> AppResult<Value> {
        if !role_allows(call.role, R::PERMISSION) {
            return Err(AppError::Denied {
                code: PERMISSION_DENIED,
            });
        }
        let input = parse::<R::Input>(input)?;
        output(&R::query(call.db, call.tenant, input).await?)
    }

    async fn call_in(_batch: &mut Batch<'_>, _input: Value) -> AppResult<Value> {
        Err(write_tool_required(R::NAME))
    }
}
