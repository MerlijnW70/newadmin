use std::future::Future;

use db::Db;
use kernel::{AppResult, Permission, TenantId};
use mail::{MailView, list_mail};

use crate::peppol_tools::DocumentIdInput;
use crate::read::ReadQuery;

pub struct MailMessages;

impl ReadQuery for MailMessages {
    const NAME: &'static str = "mail.messages";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = DocumentIdInput;
    type Output = Vec<MailView>;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: DocumentIdInput,
    ) -> impl Future<Output = AppResult<Vec<MailView>>> + Send {
        list_mail(db, tenant, input.document_id)
    }
}
