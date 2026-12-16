#![cfg(test)]

use documents::{AcceptanceChannel, Document, DocumentStatus, QuoteAcceptance};
use invoicing::AcceptQuote;
use sqlx::types::Uuid;

#[path = "support/acceptance_world.rs"]
pub mod support;

use support::{World, accept, code, fields, flyers, line, optional, pick, posters, refusal, s};

fn acceptance(document: &Document) -> &QuoteAcceptance {
    document.acceptance.as_ref().unwrap()
}

fn sums(acceptance: &QuoteAcceptance) -> [&str; 5] {
    let totals = &acceptance.totals.totals;
    [
        totals.lines_net.as_str(),
        totals.allowance_total.as_str(),
        totals.tax_exclusive.as_str(),
        totals.vat_total.as_str(),
        totals.payable.as_str(),
    ]
}

fn offer() -> Vec<documents::LineInput> {
    vec![
        posters(),
        flyers(),
        optional("Design", "50.00"),
        optional("Rush", "25.00"),
    ]
}

fn ids(quote: &Document) -> Vec<Uuid> {
    quote.lines.iter().map(|line| line.id).collect()
}

#[tokio::test]
async fn accepting_without_choices_records_the_quoted_quantities() {
    let w = World::new().await;
    let quote = w.sent(&offer()).await;
    let id = ids(&quote);
    let command = AcceptQuote {
        signer_name: "  Ann Example ".into(),
        signer_email: s(" Ann@Example.com"),
        ..accept(&quote)
    };
    let accepted = w.run(command).await.unwrap();
    assert_eq!(accepted.status, DocumentStatus::Accepted);
    assert_eq!(accepted.version, quote.version + 1);
    let record = acceptance(&accepted);
    assert_eq!(record.signer_name, "Ann Example");
    assert_eq!(record.signer_email.as_deref(), Some("ann@example.com"));
    assert_eq!(record.channel, AcceptanceChannel::Manual);
    assert_eq!(record.recorded_by, Some(w.user.as_uuid()));
    assert_eq!(record.included_optional, Vec::<Uuid>::new());
    assert_eq!(record.quantities, [pick(id[0], "500"), pick(id[1], "250")]);
    assert_eq!(record.totals.totals, quote.totals);
    assert_eq!(record.totals.optional_net, "0.00");
    assert_eq!(quote.optional_lines_net, "75.00");
    assert_eq!(
        sums(record),
        ["345.00", "34.50", "310.50", "65.21", "375.71"]
    );
    assert_eq!(record.accepted_at.len(), 27);
    let loaded = documents::get_document(w.db(), w.org, quote.id).await;
    assert_eq!(loaded.unwrap().acceptance, accepted.acceptance);
    assert_eq!(w.rows(quote.id).await, 1);
    w.drop().await;
}

#[tokio::test]
async fn an_included_optional_line_is_recorded_with_its_totals() {
    let w = World::new().await;
    let quote = w.sent(&offer()).await;
    let id = ids(&quote);
    let command = AcceptQuote {
        include_optional: Some(vec![id[2], id[2]]),
        ..accept(&quote)
    };
    let accepted = w.run(command).await.unwrap();
    let record = acceptance(&accepted);
    assert_eq!(record.included_optional, [id[2]]);
    assert_eq!(record.quantities, [pick(id[0], "500"), pick(id[1], "250")]);
    assert_eq!(
        sums(record),
        ["395.00", "39.50", "355.50", "74.66", "430.16"]
    );
    assert_eq!(record.totals.optional_net, "0.00");
    w.drop().await;
}

#[tokio::test]
async fn a_unit_tier_start_is_recorded_with_its_totals() {
    let w = World::new().await;
    let quote = w.sent(&offer()).await;
    let id = ids(&quote);
    let command = AcceptQuote {
        quantities: Some(vec![pick(id[1], "1000.00")]),
        ..accept(&quote)
    };
    let accepted = w.run(command).await.unwrap();
    let record = acceptance(&accepted);
    assert_eq!(record.quantities, [pick(id[0], "500"), pick(id[1], "1000")]);
    assert_eq!(
        sums(record),
        ["695.00", "69.50", "625.50", "131.36", "756.86"]
    );
    w.drop().await;
}

#[tokio::test]
async fn a_package_tier_is_recorded_with_its_totals() {
    let w = World::new().await;
    let quote = w.sent(&offer()).await;
    let id = ids(&quote);
    let command = AcceptQuote {
        include_optional: Some(vec![id[3]]),
        quantities: Some(vec![pick(id[0], "1000")]),
        ..accept(&quote)
    };
    let accepted = w.run(command).await.unwrap();
    let record = acceptance(&accepted);
    assert_eq!(record.included_optional, [id[3]]);
    assert_eq!(record.quantities, [pick(id[0], "1000"), pick(id[1], "250")]);
    assert_eq!(
        sums(record),
        ["410.00", "41.00", "369.00", "77.49", "446.49"]
    );
    w.drop().await;
}

#[tokio::test]
async fn invalid_choices_leave_the_quote_sent_without_a_record() {
    let w = World::new().await;
    let other = w.sent(&[optional("Elsewhere", "10.00")]).await;
    let quote = w.sent(&offer()).await;
    let id = ids(&quote);
    let refused = [
        (Some(vec![id[0]]), None, "include_optional", "unknown_line"),
        (
            Some(vec![other.lines[0].id]),
            None,
            "include_optional",
            "unknown_line",
        ),
        (
            None,
            Some(vec![pick(id[2], "1")]),
            "quantities",
            "unknown_line",
        ),
        (
            None,
            Some(vec![pick(id[1], "750")]),
            "quantities",
            "quantity_not_offered",
        ),
        (
            None,
            Some(vec![pick(id[0], "750")]),
            "quantities",
            "package_quantity_not_a_tier",
        ),
    ];
    for (include_optional, quantities, field, expected) in refused {
        let command = AcceptQuote {
            include_optional,
            quantities,
            ..accept(&quote)
        };
        let result = w.run(command).await;
        assert_eq!(fields(result), refusal(field, expected), "{expected}");
        assert_eq!(w.status(quote.id).await, DocumentStatus::Sent);
        assert_eq!(w.rows(quote.id).await, 0);
    }
    w.drop().await;
}

#[tokio::test]
async fn signers_are_checked_before_anything_is_recorded() {
    let w = World::new().await;
    let quote = w.sent(&[line("Work", "1", "100.00")]).await;
    let refused = [
        ("   ", None, "signer_name", "signer_name_required"),
        (
            &*"a".repeat(201),
            None,
            "signer_name",
            "signer_name_too_long",
        ),
        (
            "Ann Example",
            s("ann.example.com"),
            "signer_email",
            "signer_email_invalid",
        ),
    ];
    for (name, email, field, expected) in refused {
        let command = AcceptQuote {
            signer_name: name.into(),
            signer_email: email,
            ..accept(&quote)
        };
        let result = w.run(command).await;
        assert_eq!(fields(result), refusal(field, expected), "{expected}");
        assert_eq!(w.status(quote.id).await, DocumentStatus::Sent);
        assert_eq!(w.rows(quote.id).await, 0);
    }
    let longest = "a".repeat(200);
    let command = AcceptQuote {
        signer_name: longest.clone(),
        ..accept(&quote)
    };
    let accepted = w.run(command).await.unwrap();
    assert_eq!(acceptance(&accepted).signer_name, longest);
    assert_eq!(acceptance(&accepted).signer_email, None);
    w.drop().await;
}

#[tokio::test]
async fn expired_quotes_need_allow_expired() {
    let w = World::new().await;
    let quote = w.sent(&[line("Work", "1", "100.00")]).await;
    assert_eq!(quote.valid_until.as_deref(), Some("2026-04-01"));
    for allow_expired in [None, Some(false)] {
        let command = AcceptQuote {
            allow_expired,
            ..accept(&quote)
        };
        let result = w.run(command).await;
        assert_eq!(code(result), "quote_expired");
        assert_eq!(w.status(quote.id).await, DocumentStatus::Sent);
        assert_eq!(w.rows(quote.id).await, 0);
    }
    let accepted = w.run(accept(&quote)).await.unwrap();
    assert_eq!(accepted.status, DocumentStatus::Accepted);
    let again = w.run(accept(&accepted)).await;
    assert_eq!(code(again), "invalid_transition");
    assert_eq!(w.rows(quote.id).await, 1);
    w.drop().await;
}

#[tokio::test]
async fn a_quote_valid_until_today_is_not_expired() {
    let w = World::new().await;
    let sql = "SELECT to_char((now() AT TIME ZONE 'Europe/Amsterdam')::date - 1, 'YYYY-MM-DD')";
    let query = sqlx::query_scalar::<_, String>(sql);
    let yesterday = query.fetch_one(w.db().pool()).await.unwrap();
    let quote = w
        .sent_on(&[line("Work", "1", "100.00")], Some(&yesterday), 1)
        .await;
    let command = AcceptQuote {
        allow_expired: None,
        ..accept(&quote)
    };
    let accepted = w.run(command).await.unwrap();
    assert_eq!(accepted.status, DocumentStatus::Accepted);
    w.drop().await;
}

#[tokio::test]
async fn a_quote_without_choices_records_empty_arrays_and_its_own_totals() {
    let w = World::new().await;
    let quote = w.sent(&[line("Work", "2", "100.00")]).await;
    let accepted = w.run(accept(&quote)).await.unwrap();
    let record = acceptance(&accepted);
    assert_eq!(record.included_optional, Vec::<Uuid>::new());
    assert_eq!(record.quantities, Vec::new());
    assert_eq!(record.totals.totals, quote.totals);
    assert_eq!(record.totals.optional_net, quote.optional_lines_net);
    w.drop().await;
}

#[tokio::test]
async fn documents_without_a_record_show_no_acceptance() {
    let w = World::new().await;
    let quote = w.sent(&[line("Work", "1", "100.00")]).await;
    assert_eq!(quote.acceptance, None);
    let sql = "UPDATE documents SET status = 'accepted' WHERE id = $1";
    assert_eq!(w.sql(sql, quote.id).await, Ok(1));
    let loaded = documents::get_document(w.db(), w.org, quote.id)
        .await
        .unwrap();
    assert_eq!(loaded.status, DocumentStatus::Accepted);
    assert_eq!(loaded.acceptance, None);
    w.drop().await;
}

#[tokio::test]
async fn acceptance_rows_cannot_change() {
    let w = World::new().await;
    let quote = w.sent(&[line("Work", "1", "100.00")]).await;
    let accepted = w.run(accept(&quote)).await.unwrap();
    let update = "UPDATE quote_acceptances SET signer_name = 'Bob Example' WHERE document_id = $1";
    let delete = "DELETE FROM quote_acceptances WHERE document_id = $1";
    for sql in [update, delete] {
        let error = w.sql(sql, quote.id).await.unwrap_err();
        assert!(error.contains("immutable"), "{error}");
    }
    let loaded = documents::get_document(w.db(), w.org, quote.id)
        .await
        .unwrap();
    assert_eq!(loaded.acceptance, accepted.acceptance);
    w.drop().await;
}

#[tokio::test]
async fn acceptance_rows_need_a_quote_accepted_in_the_same_transaction() {
    let w = World::new().await;
    let insert = "INSERT INTO quote_acceptances (document_id, tenant_id, signer_name, channel, \
                  included_optional, quantities, totals) SELECT id, organization_id, \
                  'Ann Example', 'manual', '[]', '[]', '{}' FROM documents WHERE id = $1";
    let sent = w.sent(&[line("Work", "1", "100.00")]).await;
    let error = w.sql(insert, sent.id).await.unwrap_err();
    assert!(error.contains("is not accepted"), "{error}");
    let sql = "UPDATE documents SET status = 'accepted' WHERE id = $1";
    assert_eq!(w.sql(sql, sent.id).await, Ok(1));
    let error = w.sql(insert, sent.id).await.unwrap_err();
    assert!(error.contains("is not accepted"), "{error}");
    let other = w.sent(&[line("Work", "1", "100.00")]).await;
    let mut tx = w.db().pool().begin().await.unwrap();
    let query = sqlx::query(sql).bind(other.id);
    query.execute(&mut *tx).await.unwrap();
    let query = sqlx::query(insert).bind(other.id);
    assert_eq!(query.execute(&mut *tx).await.unwrap().rows_affected(), 1);
    tx.commit().await.unwrap();
    assert_eq!((w.rows(sent.id).await, w.rows(other.id).await), (0, 1));
    w.drop().await;
}
