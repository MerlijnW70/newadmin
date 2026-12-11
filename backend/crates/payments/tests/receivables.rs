#![cfg(test)]

use commands::{Command, execute};
use db::{Db, TestDb};
use kernel::{Actor, ActorKind, AppError, AppResult, MembershipRole as R, TenantId, UserId};
use payments::{
    Payment, ReceivablesPage, ReceivablesQuery, RecordPayment, VoidPayment, document_payments,
    receivables,
};
use sqlx::PgConnection;
use sqlx::types::Uuid;

struct World {
    test_db: TestDb,
    org: TenantId,
    other: TenantId,
    user: UserId,
    clients: Vec<Uuid>,
    numbers: u32,
}

struct Invoice<'a> {
    number: Option<&'a str>,
    status: &'a str,
    client: usize,
    price: &'a str,
    due_in: Option<i32>,
    extra: Option<&'a str>,
    source: Option<[&'a str; 3]>,
}

const PLAIN: Invoice<'static> = Invoice {
    number: None,
    status: "issued",
    client: 0,
    price: "100.00",
    due_in: Some(14),
    extra: None,
    source: None,
};

impl World {
    async fn new() -> World {
        let test_db = TestDb::create().await.unwrap();
        let pool = test_db.db().pool();
        let mut orgs = Vec::new();
        for slug in ["alpha", "beta"] {
            let sql = "INSERT INTO organizations (name, slug) VALUES ($1, $1) RETURNING id";
            let id: Uuid = sqlx::query_scalar(sql)
                .bind(slug)
                .fetch_one(pool)
                .await
                .unwrap();
            orgs.push(id);
        }
        let mut clients = Vec::new();
        for (org, name) in [
            (orgs[0], "Fictional Bakery BV"),
            (orgs[0], "Fictional Studio"),
            (orgs[1], "Fictional Other BV"),
        ] {
            let sql = "INSERT INTO clients (organization_id, kind, name) \
                       VALUES ($1, 'company', $2) RETURNING id";
            let query = sqlx::query_scalar(sql).bind(org).bind(name);
            clients.push(query.fetch_one(pool).await.unwrap());
        }
        let sql = "INSERT INTO users (email, display_name) VALUES ('u@x.test', 'U') RETURNING id";
        let user = sqlx::query_scalar(sql).fetch_one(pool).await.unwrap();
        World {
            test_db,
            org: TenantId::from_uuid(orgs[0]),
            other: TenantId::from_uuid(orgs[1]),
            user: UserId::from_uuid(user),
            clients,
            numbers: 0,
        }
    }

    fn db(&self) -> &Db {
        self.test_db.db()
    }

    async fn invoice(&mut self, spec: Invoice<'_>) -> Uuid {
        self.numbers += 1;
        let number = spec
            .number
            .map_or_else(|| format!("F-{:04}", self.numbers), String::from);
        let client = self.clients[spec.client];
        let imported = spec.status == "imported";
        let [tax_exclusive, vat_total, payable] = spec.source.map_or([None; 3], |s| s.map(Some));
        let mut tx = self.db().pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, status, client_id, locale, \
                   number, issue_date, due_date, seller, buyer, source_tax_exclusive, \
                   source_vat_total, source_payable) \
                   SELECT organization_id, 'invoice', \
                   CASE WHEN $3 THEN 'imported' ELSE 'draft' END, id, 'nl', \
                   CASE WHEN $3 THEN $2 END, CASE WHEN $3 THEN DATE '2026-01-05' END, \
                   (now() AT TIME ZONE 'Europe/Amsterdam')::date + $4, \
                   CASE WHEN $3 THEN '{}'::jsonb END, CASE WHEN $3 THEN '{}'::jsonb END, \
                   $5::numeric, $6::numeric, $7::numeric \
                   FROM clients WHERE id = $1 RETURNING id";
        let query = sqlx::query_scalar(sql)
            .bind(client)
            .bind(&number)
            .bind(imported)
            .bind(spec.due_in)
            .bind(tax_exclusive)
            .bind(vat_total)
            .bind(payable);
        let id: Uuid = query.fetch_one(&mut *tx).await.unwrap();
        Self::line(&mut tx, id, spec.price, "S", 2100).await;
        if let Some(price) = spec.extra {
            Self::line(&mut tx, id, price, "Z", 0).await;
        }
        if spec.status == "issued" {
            Self::finalize(&mut tx, id, &number, "2026-01-05").await;
        }
        tx.commit().await.unwrap();
        id
    }

    async fn finalize(conn: &mut PgConnection, id: Uuid, number: &str, date: &str) {
        let sql = "UPDATE documents SET status = 'issued', number = $2, issue_date = $3::date, \
                   seller = '{}'::jsonb, buyer = '{}'::jsonb WHERE id = $1";
        let query = sqlx::query(sql).bind(id).bind(number).bind(date);
        query.execute(conn).await.unwrap();
    }

    async fn line(conn: &mut PgConnection, id: Uuid, price: &str, category: &str, points: i32) {
        let sql = "INSERT INTO document_lines (organization_id, document_id, position, \
                   description, quantity, unit, unit_price, vat_category, vat_basis_points) \
                   SELECT organization_id, id, \
                   (SELECT count(*) + 1 FROM document_lines WHERE document_id = $1), \
                   'Fictional work', 1, 'piece', $2::numeric, $3, $4 \
                   FROM documents WHERE id = $1";
        let query = sqlx::query(sql)
            .bind(id)
            .bind(price)
            .bind(category)
            .bind(points);
        query.execute(conn).await.unwrap();
    }

    async fn credit(&mut self, invoice: Uuid, price: &str) {
        self.numbers += 1;
        let mut tx = self.db().pool().begin().await.unwrap();
        let sql = "INSERT INTO documents (organization_id, kind, client_id, locale, \
                   related_document_id, relation) \
                   SELECT organization_id, 'credit_note', client_id, 'nl', id, 'credits' \
                   FROM documents WHERE id = $1 RETURNING id";
        let query = sqlx::query_scalar(sql).bind(invoice);
        let id: Uuid = query.fetch_one(&mut *tx).await.unwrap();
        Self::line(&mut tx, id, price, "S", 2100).await;
        let number = format!("C-{:04}", self.numbers);
        Self::finalize(&mut tx, id, &number, "2026-02-01").await;
        tx.commit().await.unwrap();
    }

    async fn run<C: Command>(&self, cmd: C) -> AppResult<C::Output> {
        let actor = Actor {
            user_id: self.user,
            kind: ActorKind::Human,
        };
        execute(self.db(), actor, self.org, R::Owner, cmd).await
    }

    async fn pay(&self, document_id: Uuid, amount: &str) -> Payment {
        let input = RecordPayment {
            document_id,
            amount: amount.into(),
            paid_on: "2026-01-20".into(),
            method: "bank_transfer".into(),
            reference: None,
            note: None,
        };
        self.run(input).await.unwrap()
    }

    async fn list(&self, status: Option<&str>) -> ReceivablesPage {
        let query = ReceivablesQuery {
            status: status.map(String::from),
            ..ReceivablesQuery::default()
        };
        receivables(self.db(), self.org, query).await.unwrap()
    }

    async fn summary(&self, id: Uuid) -> (String, String) {
        let found = document_payments(self.db(), self.org, id).await.unwrap();
        (found.summary.outstanding, found.summary.status)
    }

    async fn drop(self) {
        self.test_db.drop_db().await.unwrap();
    }
}

fn pair(outstanding: &str, status: &str) -> (String, String) {
    (outstanding.to_string(), status.to_string())
}

fn numbers(page: &ReceivablesPage) -> Vec<&str> {
    page.items.iter().map(|item| item.number.as_str()).collect()
}

#[tokio::test]
async fn e1_partial_then_settled_then_partial_again_after_a_void() {
    let mut w = World::new().await;
    let invoice = w.invoice(PLAIN).await;
    assert_eq!(w.summary(invoice).await, pair("121.00", "open"));
    w.pay(invoice, "50.00").await;
    assert_eq!(w.summary(invoice).await, pair("71.00", "partial"));
    let page = w.list(Some("partial")).await;
    assert_eq!(page.items[0].paid, "50.00");
    assert_eq!(page.items[0].due, "121.00");
    let second = w.pay(invoice, "71.00").await;
    assert_eq!(w.summary(invoice).await, pair("0.00", "settled"));
    assert_eq!(w.list(None).await.count, 0);
    assert_eq!(w.list(Some("settled")).await.count, 1);
    let void = VoidPayment {
        id: second.id,
        reason: "Bounced".into(),
    };
    w.run(void).await.unwrap();
    assert_eq!(w.summary(invoice).await, pair("71.00", "partial"));
    let page = w.list(None).await;
    assert_eq!(page.count, 1);
    assert_eq!(page.items[0].outstanding, "71.00");
    assert_eq!(page.items[0].status, "partial");
    assert_eq!(page.total_outstanding, "71.00");
    w.drop().await;
}

#[tokio::test]
async fn e2_an_unpaid_invoice_ten_days_past_due_is_overdue() {
    let mut w = World::new().await;
    let late = w
        .invoice(Invoice {
            due_in: Some(-10),
            ..PLAIN
        })
        .await;
    let fresh = w.invoice(PLAIN).await;
    let found = document_payments(w.db(), w.org, late).await.unwrap();
    assert_eq!(found.summary.status, "open");
    assert!(found.summary.overdue);
    assert_eq!(found.summary.days_overdue, 10);
    let page = w.list(Some("overdue")).await;
    assert_eq!(page.count, 1);
    assert_eq!(page.items[0].document_id, late);
    assert_eq!(
        (page.items[0].overdue, page.items[0].days_overdue),
        (true, 10)
    );
    assert_eq!(page.total_overdue, "121.00");
    let all = w.list(None).await;
    assert_eq!(all.count, 2);
    assert_eq!(all.items[1].document_id, fresh);
    assert_eq!(
        (all.items[1].overdue, all.items[1].days_overdue),
        (false, 0)
    );
    assert_eq!(
        (all.total_outstanding.as_str(), all.total_overdue.as_str()),
        ("242.00", "121.00")
    );
    w.pay(late, "21.00").await;
    let page = w.list(Some("overdue")).await;
    assert_eq!(page.items[0].status, "partial");
    assert_eq!(page.total_overdue, "100.00");
    w.drop().await;
}

#[tokio::test]
async fn e3_credited_after_payment_is_overpaid_until_refunded() {
    let mut w = World::new().await;
    let invoice = w.invoice(PLAIN).await;
    w.pay(invoice, "121.00").await;
    w.credit(invoice, "-100.00").await;
    assert_eq!(w.summary(invoice).await, pair("-121.00", "overpaid"));
    let page = w.list(Some("overpaid")).await;
    assert_eq!(page.items[0].due, "0.00");
    assert_eq!(page.total_outstanding, "-121.00");
    assert_eq!(page.total_overdue, "0.00");
    w.pay(invoice, "-121.00").await;
    assert_eq!(w.summary(invoice).await, pair("0.00", "settled"));
    let unpaid = w.invoice(PLAIN).await;
    w.credit(unpaid, "-100.00").await;
    assert_eq!(w.summary(unpaid).await, pair("0.00", "settled"));
    assert_eq!(w.list(Some("settled")).await.count, 2);
    assert_eq!(w.list(Some("overpaid")).await.count, 0);
    w.drop().await;
}

#[tokio::test]
async fn e4_an_imported_invoice_owes_its_source_payable() {
    let mut w = World::new().await;
    let imported = w
        .invoice(Invoice {
            status: "imported",
            price: "82.64",
            extra: Some("0.01"),
            source: Some(["82.65", "17.36", "100.01"]),
            ..PLAIN
        })
        .await;
    let found = document_payments(w.db(), w.org, imported).await.unwrap();
    assert_eq!(found.summary.due, "100.01");
    w.pay(imported, "100.00").await;
    assert_eq!(w.summary(imported).await, pair("0.01", "partial"));
    w.pay(imported, "0.01").await;
    assert_eq!(w.summary(imported).await, pair("0.00", "settled"));
    let page = w.list(Some("all")).await;
    assert_eq!(page.items[0].due, "100.01");
    w.drop().await;
}

#[tokio::test]
async fn e5_sorted_by_due_date_with_totals_over_all_matches() {
    let mut w = World::new().await;
    for (number, due_in, client) in [
        ("F-0005", Some(5), 0),
        ("F-0001", None, 1),
        ("F-0003", Some(-3), 0),
        ("F-0004", Some(5), 1),
        ("F-0002", Some(-20), 0),
    ] {
        let spec = Invoice {
            number: Some(number),
            due_in,
            client,
            ..PLAIN
        };
        w.invoice(spec).await;
    }
    let query = |limit: Option<i64>, offset: Option<i64>| ReceivablesQuery {
        limit,
        offset,
        ..ReceivablesQuery::default()
    };
    let all = receivables(w.db(), w.org, query(None, None)).await.unwrap();
    assert_eq!(
        numbers(&all),
        ["F-0002", "F-0003", "F-0004", "F-0005", "F-0001"]
    );
    assert_eq!(all.items[4].due_date, None);
    assert_eq!(all.items[1].client_name, "Fictional Bakery BV");
    assert_eq!(all.items[1].issue_date, "2026-01-05");
    let page = receivables(w.db(), w.org, query(Some(2), None))
        .await
        .unwrap();
    assert_eq!(numbers(&page), ["F-0002", "F-0003"]);
    assert_eq!(page.count, 5);
    assert_eq!(page.total_outstanding, "605.00");
    assert_eq!(page.total_overdue, "242.00");
    let page = receivables(w.db(), w.org, query(Some(2), Some(3)))
        .await
        .unwrap();
    assert_eq!(numbers(&page), ["F-0005", "F-0001"]);
    let page = receivables(w.db(), w.org, query(Some(0), Some(-4)))
        .await
        .unwrap();
    assert_eq!(numbers(&page), ["F-0002"]);
    let page = receivables(w.db(), w.org, query(Some(500), Some(4)))
        .await
        .unwrap();
    assert_eq!(numbers(&page), ["F-0001"]);
    let studio = ReceivablesQuery {
        client_id: Some(w.clients[1]),
        ..ReceivablesQuery::default()
    };
    let page = receivables(w.db(), w.org, studio).await.unwrap();
    assert_eq!(numbers(&page), ["F-0004", "F-0001"]);
    assert_eq!(page.items[0].client_id, w.clients[1]);
    assert_eq!(page.total_overdue, "0.00");
    w.drop().await;
}

#[tokio::test]
async fn r5_status_filters_limits_and_tenants() {
    let mut w = World::new().await;
    let open = w.invoice(PLAIN).await;
    let partial = w.invoice(PLAIN).await;
    w.pay(partial, "1.00").await;
    let settled = w.invoice(PLAIN).await;
    w.pay(settled, "121.00").await;
    let overpaid = w.invoice(PLAIN).await;
    w.pay(overpaid, "122.00").await;
    w.invoice(Invoice {
        status: "draft",
        ..PLAIN
    })
    .await;
    let cases: [(Option<&str>, Vec<Uuid>); 8] = [
        (None, vec![open, partial]),
        (Some("unsettled"), vec![open, partial]),
        (Some("open"), vec![open]),
        (Some("partial"), vec![partial]),
        (Some("overdue"), vec![]),
        (Some("overpaid"), vec![overpaid]),
        (Some("settled"), vec![settled]),
        (Some("all"), vec![open, partial, settled, overpaid]),
    ];
    for (status, expected) in cases {
        let page = w.list(status).await;
        let ids: Vec<Uuid> = page.items.iter().map(|item| item.document_id).collect();
        assert_eq!(ids, expected, "{status:?}");
        assert_eq!(page.count, expected.len(), "{status:?}");
    }
    for status in ["", "Open", "paid", "draft"] {
        let query = ReceivablesQuery {
            status: Some(status.into()),
            ..ReceivablesQuery::default()
        };
        let result = receivables(w.db(), w.org, query).await;
        let Err(AppError::BadRequest { code, .. }) = result else {
            unreachable!("{result:?}")
        };
        assert_eq!(code, "invalid_status");
    }
    let foreign = ReceivablesQuery {
        status: Some("all".into()),
        ..ReceivablesQuery::default()
    };
    let page = receivables(w.db(), w.other, foreign).await.unwrap();
    assert_eq!((page.count, page.items.len()), (0, 0));
    assert_eq!(page.total_outstanding, "0.00");
    w.drop().await;
}
