#![cfg(test)]

use commands::Command;
use documents::DocumentKind;
use kernel::{AppError, MembershipRole as R, Permission};
use numbering::series::{INVALID_NEXT, TEMPLATE_SHARED};
use numbering::series::{STALE_NOUN, invalid_next, would_reuse_number};
use numbering::template::INVALID_TEMPLATE;
use numbering::template::RESET_NEEDS_PERIOD_TOKEN;
use numbering::{
    Numbering, Reset, SERIES_KINDS, SeriesView, SetNext, UpdateSeries, get_numbering, parse_kind,
    partner,
};
use numbering_world::{World, field_codes, one, set_next, update, view};

#[path = "support/numbering_world.rs"]
pub mod numbering_world;

#[test]
fn command_metadata_and_kinds_are_fixed() {
    assert_eq!(UpdateSeries::NAME, "numbering.update_series");
    assert_eq!(SetNext::NAME, "numbering.set_next");
    assert_eq!(UpdateSeries::PERMISSION, Permission::OrgManage);
    assert_eq!(SetNext::PERMISSION, Permission::OrgManage);
    assert_eq!(
        SERIES_KINDS,
        [
            DocumentKind::Invoice,
            DocumentKind::Quote,
            DocumentKind::CreditNote
        ]
    );
    for (kind, text) in [
        (DocumentKind::Invoice, "invoice"),
        (DocumentKind::Quote, "quote"),
        (DocumentKind::CreditNote, "credit_note"),
    ] {
        assert_eq!(kind.as_str(), text);
        assert_eq!(parse_kind(text), Ok(kind));
    }
    for bad in ["foo", "Invoice", ""] {
        let error = parse_kind(bad).unwrap_err();
        assert_eq!(error.code(), "invalid_kind");
        assert_eq!(error.status_code(), 400);
    }
    assert_eq!(AppError::stale_version(STALE_NOUN).code(), "stale_version");
    assert_eq!(would_reuse_number().code(), "would_reuse_number");
    assert_eq!(would_reuse_number().status_code(), 409);
    assert_eq!(
        field_codes::<()>(Err(invalid_next())),
        one("next", INVALID_NEXT)
    );
}

#[tokio::test]
async fn e1_a_new_organization_gets_the_default_series() {
    let w = World::new().await;
    let (year, _, _) = w.today().await;
    let numbering = get_numbering(w.db(), w.org).await.unwrap();
    let invoice = SeriesView {
        kind: DocumentKind::Invoice,
        template: "F-{YYYY}-{SEQ:4}".into(),
        reset: Reset::Yearly,
        version: 0,
        next_number: format!("F-{year}-0001"),
        period: year.clone(),
    };
    let quote = SeriesView {
        kind: DocumentKind::Quote,
        template: "O-{YYYY}-{SEQ:4}".into(),
        next_number: format!("O-{year}-0001"),
        ..invoice.clone()
    };
    let credit_note = SeriesView {
        kind: DocumentKind::CreditNote,
        template: "C-{YYYY}-{SEQ:4}".into(),
        next_number: format!("C-{year}-0001"),
        ..invoice.clone()
    };
    assert_eq!(
        numbering,
        Numbering {
            series: vec![invoice, quote, credit_note]
        }
    );
    w.numbers(
        w.org,
        documents::DocumentKind::Invoice,
        &format!("{year}-01-01"),
        3,
    )
    .await;
    let numbering = get_numbering(w.db(), w.org).await.unwrap();
    assert_eq!(numbering.series[0].next_number, format!("F-{year}-0004"));
    assert_eq!(numbering.series[1].next_number, format!("O-{year}-0001"));
    w.drop().await;
}

#[tokio::test]
async fn e7_update_series_is_versioned_and_validated() {
    let w = World::new().await;
    let (year, month, compact) = w.today().await;
    let template = "INV-{YYYY}{MM}-{SEQ:4}";
    let saved = w
        .run(
            w.org,
            R::Owner,
            update(DocumentKind::Invoice, 0, template, "monthly"),
        )
        .await;
    let next = format!("INV-{compact}-0001");
    let expected = view(
        DocumentKind::Invoice,
        template,
        Reset::Monthly,
        1,
        &month,
        next,
    );
    assert_eq!(saved, Ok(expected.clone()));
    let again = w
        .run(
            w.org,
            R::Owner,
            update(DocumentKind::Invoice, 0, template, "monthly"),
        )
        .await;
    assert_eq!(again, Err(AppError::stale_version(STALE_NOUN)));
    let later = w
        .run(
            w.org,
            R::Admin,
            update(DocumentKind::Invoice, 1, "F{YY}-{SEQ:3}", "yearly"),
        )
        .await;
    let short = year.get(2..).unwrap();
    let next = format!("F{short}-001");
    let yearly = view(
        DocumentKind::Invoice,
        "F{YY}-{SEQ:3}",
        Reset::Yearly,
        2,
        &year,
        next,
    );
    assert_eq!(later, Ok(yearly.clone()));
    for version in [1, 3, -1] {
        let stale = update(DocumentKind::Invoice, version, template, "monthly");
        assert_eq!(
            w.run(w.org, R::Owner, stale).await,
            Err(AppError::stale_version(STALE_NOUN))
        );
    }
    let bad = w
        .run(
            w.org,
            R::Owner,
            update(DocumentKind::Invoice, 2, "F-{SEQ:4}", "yearly"),
        )
        .await;
    assert_eq!(field_codes(bad), one("reset", RESET_NEEDS_PERIOD_TOKEN));
    let bad = w
        .run(
            w.org,
            R::Owner,
            update(DocumentKind::Quote, 0, "F {SEQ:4}", "never"),
        )
        .await;
    assert_eq!(field_codes(bad), one("template", INVALID_TEMPLATE));
    let numbering = get_numbering(w.db(), w.org).await.unwrap();
    assert_eq!(numbering.series[0], yearly);
    assert_eq!(numbering.series[1].version, 0);
    let untouched = get_numbering(w.db(), w.other).await.unwrap();
    assert_eq!(untouched.series[0].template, "F-{YYYY}-{SEQ:4}");
    w.drop().await;
}

#[tokio::test]
async fn e7_members_are_denied_and_tenants_are_isolated() {
    let w = World::new().await;
    for role in [R::Member, R::Bookkeeper, R::ReadOnly] {
        let denied = w
            .run(
                w.org,
                role,
                update(DocumentKind::Invoice, 0, "F{YYYY}{SEQ:4}", "yearly"),
            )
            .await;
        assert_eq!(denied.unwrap_err().code(), "permission_denied", "{role:?}");
        let denied = w
            .run(w.org, role, set_next(DocumentKind::Invoice, None, 9))
            .await;
        assert_eq!(denied.unwrap_err().code(), "permission_denied", "{role:?}");
    }
    w.numbers(w.other, documents::DocumentKind::Invoice, "2026-03-03", 5)
        .await;
    let elsewhere = set_next(DocumentKind::Invoice, Some("2026-03-03"), 70);
    w.run(w.other, R::Owner, elsewhere).await.unwrap();
    assert_eq!(
        w.allocate(w.org, documents::DocumentKind::Invoice, "2026-03-03")
            .await
            .unwrap(),
        "F-2026-0001"
    );
    assert_eq!(
        w.allocate(w.other, documents::DocumentKind::Invoice, "2026-03-03")
            .await
            .unwrap(),
        "F-2026-0070"
    );
    w.drop().await;
}

#[tokio::test]
async fn a_corrupt_stored_series_is_an_internal_error() {
    let w = World::new().await;
    let mut tx = w.db().tenant_tx(w.org).await.unwrap();
    sqlx::query("INSERT INTO number_series VALUES ($1, 'invoice', 'x', 'yearly', 1)")
        .bind(w.org.as_uuid())
        .execute(tx.conn())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let error = get_numbering(w.db(), w.org).await.unwrap_err();
    assert_eq!(
        error,
        AppError::Internal("stored numbering series is invalid: x".into())
    );
    w.drop().await;
}

#[tokio::test]
async fn counters_and_series_are_tenant_rows_without_delete() {
    let w = World::new().await;
    w.allocate(w.org, documents::DocumentKind::Invoice, "2026-03-03")
        .await
        .unwrap();
    let mut tx = w.db().tenant_tx(w.other).await.unwrap();
    let seen: i64 = sqlx::query_scalar("SELECT count(*) FROM number_counters")
        .fetch_one(tx.conn())
        .await
        .unwrap();
    assert_eq!(seen, 0);
    tx.commit().await.unwrap();
    for table in ["number_counters", "number_series"] {
        let mut tx = w.db().tenant_tx(w.org).await.unwrap();
        let sql = format!("DELETE FROM {table}");
        let refused = sqlx::query(&sql).execute(tx.conn()).await;
        assert!(refused.is_err(), "{table}");
        tx.rollback().await.unwrap();
    }
    w.drop().await;
}

#[tokio::test]
async fn e3_invoices_and_credit_notes_keep_different_templates() {
    let w = World::new().await;
    assert_eq!(
        partner(DocumentKind::Invoice),
        Some(DocumentKind::CreditNote)
    );
    assert_eq!(
        partner(DocumentKind::CreditNote),
        Some(DocumentKind::Invoice)
    );
    assert_eq!(partner(DocumentKind::Quote), None);
    let shared = update(DocumentKind::CreditNote, 0, "F-{YYYY}-{SEQ:4}", "yearly");
    let refused = w.run(w.org, R::Owner, shared).await;
    assert_eq!(field_codes(refused), one("template", TEMPLATE_SHARED));
    assert_eq!(TEMPLATE_SHARED.as_str(), "template_shared");
    let shared = update(DocumentKind::Invoice, 0, "C-{YYYY}-{SEQ:4}", "yearly");
    let refused = w.run(w.org, R::Owner, shared).await;
    assert_eq!(field_codes(refused), one("template", TEMPLATE_SHARED));
    let quote = update(DocumentKind::Quote, 0, "F-{YYYY}-{SEQ:4}", "yearly");
    w.run(w.org, R::Owner, quote).await.unwrap();
    let moved = update(DocumentKind::Invoice, 0, "INV-{YYYY}-{SEQ:4}", "yearly");
    w.run(w.org, R::Owner, moved).await.unwrap();
    let freed = update(DocumentKind::CreditNote, 0, "F-{YYYY}-{SEQ:4}", "yearly");
    w.run(w.org, R::Owner, freed).await.unwrap();
    let back = update(DocumentKind::Invoice, 1, "F-{YYYY}-{SEQ:4}", "yearly");
    let refused = w.run(w.org, R::Owner, back).await;
    assert_eq!(field_codes(refused), one("template", TEMPLATE_SHARED));
    let elsewhere = update(DocumentKind::CreditNote, 0, "INV-{YYYY}-{SEQ:4}", "yearly");
    w.run(w.other, R::Owner, elsewhere).await.unwrap();
    w.drop().await;
}
