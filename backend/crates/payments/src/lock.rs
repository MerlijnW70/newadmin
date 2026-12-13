use db::DbError;
use kernel::AppResult;
use sqlx::PgConnection;
use sqlx::types::Uuid;

pub fn lock_order(ids: &[Uuid]) -> Vec<Uuid> {
    let mut ordered = ids.to_vec();
    ordered.sort_unstable();
    ordered.dedup();
    ordered
}

pub async fn lock_invoices(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<Vec<Uuid>> {
    let locked =
        sqlx::query_scalar("SELECT id FROM documents WHERE id = ANY($1) ORDER BY id FOR UPDATE")
            .bind(lock_order(ids))
            .fetch_all(conn)
            .await
            .map_err(DbError::from)?;
    Ok(locked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_locked_once_in_ascending_order() {
        let low = Uuid::from_u128(1);
        let mid = Uuid::from_u128(2);
        let high = Uuid::from_u128(3);
        assert_eq!(lock_order(&[high, low, mid, low]), vec![low, mid, high]);
        assert!(lock_order(&[]).is_empty());
    }
}
