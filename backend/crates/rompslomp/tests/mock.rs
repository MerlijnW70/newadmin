use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};

pub const TOKEN: &str = "test-token-not-real";
pub const COMPANY: &str = "4242";
pub const CONTACTS_PER_PAGE: usize = 2;

#[derive(Default)]
pub struct MockState {
    pub rate_limits: AtomicUsize,
    pub unauthorized: AtomicBool,
    pub usd: AtomicBool,
    pub no_total: AtomicBool,
    pub delay_ms: AtomicU64,
    pub requests: Mutex<Vec<String>>,
}

pub struct Mock {
    pub base_url: String,
    pub state: Arc<MockState>,
}

impl Mock {
    pub async fn start() -> Mock {
        let state = Arc::new(MockState::default());
        let app = Router::new()
            .route("/api/v1/companies/{company}/{resource}", get(serve))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Mock {
            base_url: format!("http://{address}"),
            state,
        }
    }

    pub fn requests(&self) -> Vec<String> {
        self.state.requests.lock().unwrap().clone()
    }

    pub fn requests_for(&self, resource: &str) -> Vec<String> {
        let prefix = format!("{resource}?");
        let all = self.requests();
        all.into_iter().filter(|r| r.starts_with(&prefix)).collect()
    }
}

fn line(
    description: &str,
    extended: Value,
    price: &str,
    quantity: &str,
    vat: (&str, i64),
) -> Value {
    json!({
        "id": 1, "description": description, "extended_description": extended,
        "price_per_unit": price, "quantity": quantity, "vat_rate": vat.0,
        "vat_type_id": vat.1, "price_with_vat": "0.0", "product_id": null,
    })
}

pub fn vat_types() -> Value {
    json!([
        { "id": 11, "name": "vat_high", "friendly_name": "hoog", "value": "0.21" },
        { "id": 12, "name": "vat_low_new", "friendly_name": "laag", "value": "0.09" },
        { "id": 13, "name": "vat_zero", "friendly_name": "0%", "value": "0.0" },
    ])
}

pub fn contacts() -> Value {
    json!([
        { "id": 101, "is_individual": false, "is_supplier": false,
          "company_name": "Voorbeeld Studio BV", "contact_person_name": "Test Contact",
          "contact_person_email_address": "studio@example.test", "address": "Teststraat 1",
          "zipcode": "1234 AB", "city": "Teststad", "country_code": "nl",
          "phone": "+31 20 000 0000", "vat_number": "NL000099998B57", "kvk_number": "00000001",
          "contact_number": "K0001" },
        { "id": 102, "is_individual": true, "is_supplier": false, "company_name": null,
          "contact_person_name": "Test Persoon", "contact_person_email_address": "persoon@example.test",
          "address": null, "zipcode": null, "city": "Voorbeelddorp", "country_code": "nl",
          "phone": null, "vat_number": null, "kvk_number": null },
        { "id": 103, "is_individual": false, "is_supplier": true,
          "company_name": "Leverancier Test BV", "contact_person_name": null,
          "contact_person_email_address": null, "address": null, "zipcode": null, "city": null,
          "country_code": "nl", "phone": null, "vat_number": null, "kvk_number": null },
    ])
}

fn credit_invoice() -> Value {
    json!({ "id": 202, "invoice_number": "2026-0002", "date": "2026-02-01",
            "due_date": "2026-03-01", "status": "published", "payment_status": "paid",
            "currency": "eur", "contact_id": 102, "description": null,
            "price_without_vat": "-50.0", "vat_amount": "-10.5", "price_with_vat": "-60.5",
            "invoice_lines": [line("Correctie", Value::Null, "50.0", "-1.0", ("0.21", 11))] })
}

pub fn sales_invoices(usd: bool) -> Value {
    let mut invoices = vec![
        json!({ "id": 201, "invoice_number": "2026-0001", "date": "2026-01-05",
                "due_date": "2026-02-04", "status": "published", "payment_status": "unpaid",
                "currency": "EUR", "contact_id": 101, "description": "Werk in januari",
                "price_without_vat": "100.0", "vat_amount": "21.0", "price_with_vat": "121.0",
                "payment_method": "pay_transfer",
                "invoice_lines": [line("Advies", json!("Twee uur advieswerk"), "50.0", "2.0", ("0.21", 11))] }),
        credit_invoice(),
        json!({ "id": 203, "invoice_number": null, "date": "2026-03-01", "due_date": null,
                "status": "concept", "payment_status": "unpaid", "currency": "eur",
                "contact_id": 101, "description": null, "price_without_vat": "10.0",
                "vat_amount": "2.1", "price_with_vat": "12.1",
                "invoice_lines": [line("Concept", Value::Null, "10.0", "1.0", ("0.21", 11))] }),
    ];
    if usd {
        invoices.push(
            json!({ "id": 204, "invoice_number": "2026-0004", "date": "2026-03-02",
            "due_date": null, "status": "published", "payment_status": null, "currency": "usd",
            "contact_id": 101, "description": null, "price_without_vat": "10.0",
            "vat_amount": "0.0", "price_with_vat": "10.0",
            "invoice_lines": [line("Dollars", Value::Null, "10.0", "1.0", ("0.0", 13))] }),
        );
    }
    Value::Array(invoices)
}

pub fn quotations() -> Value {
    json!([
        { "id": 301, "invoice_number": "2026-O001", "date": "2026-01-10", "contact_id": 101,
          "status": "approved", "template_id": null, "sign_url": null,
          "invoice_lines": [line("Ontwerp", Value::Null, "40.0", "3.0", ("0.09", 12))] },
        { "id": 302, "invoice_number": null, "date": "2026-01-11", "contact_id": 102,
          "status": "concept", "invoice_lines": [] },
    ])
}

fn items(state: &MockState, resource: &str, selection: &str) -> Option<Value> {
    match (resource, selection) {
        ("vat_types", _) => Some(vat_types()),
        ("contacts", "customers") => Some(contacts()),
        ("sales_invoices", "credit_invoices") => Some(json!([credit_invoice()])),
        ("sales_invoices", "") => Some(sales_invoices(state.usd.load(Ordering::SeqCst))),
        ("quotations", "") => Some(quotations()),
        _ => None,
    }
}

async fn serve(
    State(state): State<Arc<MockState>>,
    Path((company, resource)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let selection = query.get("selection").cloned().unwrap_or_default();
    let page: usize = query.get("page").and_then(|p| p.parse().ok()).unwrap_or(0);
    let asked: usize = query
        .get("per_page")
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    let record = format!("{resource}?selection={selection}&page={page}&per_page={asked}");
    state.requests.lock().unwrap().push(record);
    let delay = state.delay_ms.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(delay)).await;
    let bearer = format!("Bearer {TOKEN}");
    let authorized = headers
        .get(header::AUTHORIZATION)
        .is_some_and(|v| v == bearer.as_str());
    if !authorized || state.unauthorized.load(Ordering::SeqCst) {
        return (StatusCode::UNAUTHORIZED, "{}").into_response();
    }
    if headers
        .get(header::ACCEPT)
        .is_none_or(|v| v != "application/json")
    {
        return StatusCode::NOT_ACCEPTABLE.into_response();
    }
    let limited = state.rate_limits.load(Ordering::SeqCst);
    if limited > 0 {
        state.rate_limits.store(limited - 1, Ordering::SeqCst);
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "0")]).into_response();
    }
    let Some(Value::Array(all)) =
        items(&state, &resource, &selection).filter(|_| company == COMPANY)
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let per_page = if resource == "contacts" {
        CONTACTS_PER_PAGE
    } else {
        asked
    };
    let start = page.saturating_sub(1) * per_page;
    let slice: Vec<Value> = all.iter().skip(start).take(per_page).cloned().collect();
    let body = json!({ resource.clone(): slice }).to_string();
    let mut response = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body,
    )
        .into_response();
    if !state.no_total.load(Ordering::SeqCst) {
        let total = header::HeaderValue::from(all.len());
        response.headers_mut().insert("x-total", total);
    }
    response
}
