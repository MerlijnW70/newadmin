use std::future::Future;

use db::Db;
use documents::{PriceEntry, PriceQuery, price_history};
use kernel::{AppResult, Permission, TenantId};

use crate::read::ReadQuery;

pub struct PriceHistory;

impl ReadQuery for PriceHistory {
    const NAME: &'static str = "documents.price_history";
    const PERMISSION: Permission = Permission::DocumentsRead;
    type Input = PriceQuery;
    type Output = Vec<PriceEntry>;

    fn query(
        db: &Db,
        tenant: TenantId,
        input: PriceQuery,
    ) -> impl Future<Output = AppResult<Vec<PriceEntry>>> + Send {
        price_history(db, tenant, input)
    }
}
