use std::future::Future;

use bank::{TransactionsPage, TransactionsQuery, list_transactions};
use db::Db;
use kernel::{AppResult, Permission, TenantId};

use crate::read::ReadQuery;

pub struct BankListTransactions;

impl ReadQuery for BankListTransactions {
    const NAME: &'static str = "bank.list_transactions";
    const PERMISSION: Permission = Permission::InvoicesIssue;
    type Input = TransactionsQuery;
    type Output = TransactionsPage;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: TransactionsQuery,
    ) -> impl Future<Output = AppResult<TransactionsPage>> + Send {
        list_transactions(db, tenant, input)
    }
}
