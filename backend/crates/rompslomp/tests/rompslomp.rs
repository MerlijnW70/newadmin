#![cfg(test)]

mod mock;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;

use documents::DocumentKind;
use importer::documents::paid_unknown;
use importer::{ImportError, ImportWarning, RecordKind};
use kernel::AppError;
use kernel::codes::UNSUPPORTED_CURRENCY;
use mock::{COMPANY, Mock, TOKEN};
use rompslomp::map::map_invoice;
use rompslomp::model::{Contact, SalesInvoice};
use rompslomp::{AdapterSummary, RompslompClient, fetch_batch};

fn client(mock: &Mock) -> RompslompClient {
    RompslompClient::new(&mock.base_url, TOKEN, COMPANY).unwrap()
}

async fn contacts(client: &RompslompClient) -> Result<Vec<Contact>, AppError> {
    client
        .get_all("contacts", &[("selection", "customers")])
        .await
}

fn contact_page(page: usize) -> String {
    format!("contacts?selection=customers&page={page}&per_page=100")
}

#[tokio::test]
async fn e1_contacts_across_two_pages_are_fetched_once() {
    let mock = Mock::start().await;
    let found = contacts(&client(&mock)).await.unwrap();
    let ids: Vec<i64> = found.iter().map(|c| c.id).collect();
    assert_eq!(ids, vec![101, 102, 103]);
    assert_eq!(mock.requests(), vec![contact_page(1), contact_page(2)]);
}

#[tokio::test]
async fn e1_without_x_total_paging_stops_at_the_first_empty_page() {
    let mock = Mock::start().await;
    mock.state.no_total.store(true, Ordering::SeqCst);
    let found = contacts(&client(&mock)).await.unwrap();
    assert_eq!(found.len(), 3);
    let pages = vec![contact_page(1), contact_page(2), contact_page(3)];
    assert_eq!(mock.requests(), pages);
}

#[tokio::test]
async fn e1_the_page_cap_is_source_too_large() {
    let mock = Mock::start().await;
    let capped = client(&mock).with_page_cap(1);
    let error = contacts(&capped).await.unwrap_err();
    assert_eq!(
        (error.code().as_str(), error.status_code()),
        ("source_too_large", 409)
    );
    assert_eq!(mock.requests(), vec![contact_page(1)]);
    let two = client(&mock).with_page_cap(2);
    assert_eq!(contacts(&two).await.unwrap().len(), 3);
}

#[tokio::test]
async fn e2_one_rate_limit_is_retried_and_the_run_succeeds() {
    let mock = Mock::start().await;
    mock.state.rate_limits.store(1, Ordering::SeqCst);
    let (batch, _, errors) = fetch_batch(&client(&mock)).await.unwrap();
    assert_eq!((batch.clients.len(), errors), (2, vec![]));
    let vat = mock.requests_for("vat_types");
    assert_eq!(vat.len(), 2);
    assert_eq!(vat[0], vat[1]);
}

#[tokio::test]
async fn e2_six_rate_limits_are_source_rate_limited() {
    let mock = Mock::start().await;
    mock.state.rate_limits.store(5, Ordering::SeqCst);
    assert_eq!(contacts(&client(&mock)).await.unwrap().len(), 3);
    assert_eq!(mock.requests_for("contacts").len(), 7);
    let mock = Mock::start().await;
    mock.state.rate_limits.store(6, Ordering::SeqCst);
    let error = contacts(&client(&mock)).await.unwrap_err();
    assert_eq!(
        (error.code().as_str(), error.status_code()),
        ("source_rate_limited", 400)
    );
    assert_eq!(mock.requests(), vec![contact_page(1); 6]);
}

#[tokio::test]
async fn e2_a_401_is_source_auth_failed_without_the_token() {
    let mock = Mock::start().await;
    mock.state.unauthorized.store(true, Ordering::SeqCst);
    let error = fetch_batch(&client(&mock)).await.unwrap_err();
    assert_eq!(
        (error.code().as_str(), error.status_code()),
        ("source_auth_failed", 400)
    );
    let text = format!("{error} {error:?}");
    assert!(!text.contains(TOKEN), "{text}");
    let mock = Mock::start().await;
    let wrong = RompslompClient::new(&mock.base_url, "other-fake-token", COMPANY).unwrap();
    assert_eq!(
        contacts(&wrong).await.unwrap_err().code(),
        "source_auth_failed"
    );
}

#[tokio::test]
async fn wrong_companies_and_dead_hosts_have_their_codes() {
    let mock = Mock::start().await;
    let other = RompslompClient::new(&mock.base_url, TOKEN, "9999").unwrap();
    assert_eq!(
        contacts(&other).await.unwrap_err().code(),
        "source_not_found"
    );
    let slash = format!("{}/", mock.base_url);
    let trailing = RompslompClient::new(&slash, TOKEN, COMPANY).unwrap();
    assert_eq!(contacts(&trailing).await.unwrap().len(), 3);
    let dead = RompslompClient::new("http://127.0.0.1:9", TOKEN, COMPANY).unwrap();
    assert_eq!(
        contacts(&dead).await.unwrap_err().code(),
        "source_unavailable"
    );
    let unknown = client(&mock).get_all::<Contact>("contacts", &[]).await;
    assert_eq!(unknown.unwrap_err().code(), "source_not_found");
    let shape = client(&mock).get_all::<String>("vat_types", &[]).await;
    assert_eq!(shape.unwrap_err().code(), "source_unavailable");
}

#[tokio::test]
async fn r6_fetch_calls_in_order_and_summarises() {
    let mock = Mock::start().await;
    let (batch, summary, errors) = fetch_batch(&client(&mock)).await.unwrap();
    let expected = AdapterSummary {
        contacts: 2,
        invoices: 1,
        credit_notes: 1,
        quotes: 1,
        skipped_drafts: 2,
        skipped_suppliers: 1,
    };
    assert_eq!((summary, errors), (expected, vec![]));
    let order: Vec<String> = mock.requests();
    let expected_order = [
        "vat_types?selection=&page=1&per_page=100",
        "contacts?selection=customers&page=1&per_page=100",
        "contacts?selection=customers&page=2&per_page=100",
        "sales_invoices?selection=credit_invoices&page=1&per_page=100",
        "sales_invoices?selection=&page=1&per_page=100",
        "quotations?selection=&page=1&per_page=100",
    ];
    assert_eq!(order, expected_order);
    let kinds: Vec<(DocumentKind, &str, &str)> = batch
        .documents
        .iter()
        .map(|d| (d.kind, d.external_id.as_str(), d.number.as_str()))
        .collect();
    let expected_kinds = vec![
        (DocumentKind::Invoice, "invoice-201", "2026-0001"),
        (DocumentKind::CreditNote, "credit_note-202", "2026-0002"),
        (DocumentKind::Quote, "quote-301", "2026-O001"),
    ];
    assert_eq!(kinds, expected_kinds);
    let line = &batch.documents[0].lines[0];
    assert_eq!(line.description, "Advies\nTwee uur advieswerk");
    assert_eq!(
        (line.vat.category.as_str(), line.vat.basis_points),
        ("S", 2100)
    );
    let quote_vat = &batch.documents[2].lines[0].vat;
    assert_eq!(
        (quote_vat.category.as_str(), quote_vat.basis_points),
        ("S", 900)
    );
}

#[tokio::test]
async fn e5_a_usd_invoice_is_an_adapter_error() {
    let mock = Mock::start().await;
    mock.state.usd.store(true, Ordering::SeqCst);
    let (batch, summary, errors) = fetch_batch(&client(&mock)).await.unwrap();
    let expected = ImportError::new(
        RecordKind::Document,
        "invoice-204",
        "currency",
        UNSUPPORTED_CURRENCY,
    );
    assert_eq!(errors, vec![expected]);
    assert_eq!((batch.documents.len(), summary.invoices), (3, 1));
}

fn api_invoice(id: i64, status: Option<&str>, payable: Option<&str>) -> SalesInvoice {
    SalesInvoice {
        id,
        invoice_number: Some(format!("2026-{id}")),
        date: Some("2026-01-05".into()),
        payment_status: status.map(String::from),
        contact_id: Some(101),
        price_without_vat: Some("500.00".into()),
        vat_amount: Some("105.00".into()),
        price_with_vat: payable.map(String::from),
        ..SalesInvoice::default()
    }
}

#[tokio::test]
async fn e5_the_payment_status_decides_the_paid_amount() {
    let mock = Mock::start().await;
    let (batch, _, _) = fetch_batch(&client(&mock)).await.unwrap();
    let paid: Vec<Option<&str>> = batch
        .documents
        .iter()
        .map(|d| d.source_paid.as_deref())
        .collect();
    assert_eq!(paid, [Some("0"), None, None]);
    let types = HashMap::new();
    let credits = HashSet::from([9]);
    let map = |invoice: SalesInvoice| map_invoice(&invoice, &credits, &types).unwrap();
    let cases = [
        (Some("paid"), Some("605.00"), Some("605.00")),
        (Some("unpaid"), Some("605.00"), Some("0")),
        (Some("partially_paid"), Some("605.00"), None),
        (Some("paid"), None, None),
        (Some("unpaid"), None, None),
        (Some("late"), Some("605.00"), None),
        (None, Some("605.00"), None),
    ];
    for (status, payable, expected) in cases {
        let document = map(api_invoice(1, status, payable));
        assert_eq!(document.source_paid.as_deref(), expected, "{status:?}");
    }
    let credit = map(api_invoice(9, Some("paid"), Some("-60.50")));
    assert_eq!(
        (credit.kind, credit.source_paid),
        (DocumentKind::CreditNote, None)
    );
    let partial = map(api_invoice(1, Some("partially_paid"), Some("605.00")));
    let warning = ImportWarning {
        code: "paid_amount_unknown".into(),
        external_id: "invoice-1".into(),
        field: "source_paid".into(),
        ours: String::new(),
        theirs: "partially_paid".into(),
    };
    assert_eq!(paid_unknown(&partial), Some(warning));
    assert_eq!(
        paid_unknown(&map(api_invoice(1, Some("paid"), Some("605.00")))),
        None
    );
}
