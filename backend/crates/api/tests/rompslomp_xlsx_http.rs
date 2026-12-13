#![cfg(test)]

use api::{AppState, build_router};
use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use config::{AppIdentity, Settings};
use db::{Db, TestDb};
use http_body_util::BodyExt;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook};
use serde_json::{Value, json};
use tower::ServiceExt;

const DRY_RUN: &str = "/api/v1/imports/rompslomp-xlsx/dry-run";
const COMMIT: &str = "/api/v1/imports/rompslomp-xlsx";
const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
const JSON: &str = "application/json";
const REGISTER: &str = "/api/v1/auth/register";
const LIMIT: usize = 25 * 1024 * 1024;
const HEADERS: &str = "Factuurnummer|Status|Datum|Beschrijving|Bedrag excl. BTW|\
     Bedrag incl. BTW|BTW|Factuurregels|Klantnummer|Klant bedrijfsnaam|Klant naam|\
     Klant emailadres|Klant adres|Klant postcode|Klant plaats|Klant land|Klant btw-nummer|\
     Vervaldatum|Opmerking op factuur|Betaald Totaal|Extra";

fn app(db: &Db) -> Router {
    let settings = Settings::from_lookup(&|_| None).unwrap();
    let identity = AppIdentity {
        name: "Test App".into(),
        slug: "test-app".into(),
    };
    build_router(AppState::new(identity, settings, Some(db.clone())))
}

struct Reply {
    status: u16,
    cookies: Vec<String>,
    body: Value,
    text: String,
}

impl Reply {
    fn cookie(&self, name: &str) -> String {
        let prefix = format!("{name}=");
        let found = self.cookies.iter().find(|c| c.starts_with(&prefix));
        let rest = &found.unwrap()[prefix.len()..];
        rest.split(';').next().unwrap().to_string()
    }

    fn is(&self, status: u16) -> &Value {
        assert_eq!(self.status, status, "{}", self.text);
        &self.body
    }

    fn fails(&self, status: u16, code: &str) {
        assert_eq!(self.is(status)["error"]["code"], code, "{}", self.text);
    }
}

struct User {
    app: Router,
    cookie: String,
    csrf: String,
    org: Value,
}

impl User {
    fn from_reply(app: &Router, reply: &Reply) -> User {
        assert!(reply.status < 300, "{}", reply.text);
        User {
            app: app.clone(),
            cookie: format!("session={}", reply.cookie("session")),
            csrf: reply.cookie("csrf"),
            org: reply.body["active_organization_id"].clone(),
        }
    }

    async fn register(app: &Router, email: &str) -> User {
        let body = json!({ "email": email, "password": "correct horse battery",
                           "display_name": email, "organization_name": email });
        let reply = send(app, "POST", REGISTER, ("", ""), body_of(&body)).await;
        User::from_reply(app, &reply)
    }

    async fn go(&self, method: &str, uri: &str, body: Value) -> Reply {
        let auth = (self.cookie.as_str(), self.csrf.as_str());
        let body = (!body.is_null()).then(|| body_of(&body)).flatten();
        send(&self.app, method, uri, auth, body).await
    }

    async fn upload(&self, uri: &str, content_type: &str, bytes: Vec<u8>) -> Reply {
        let auth = (self.cookie.as_str(), self.csrf.as_str());
        send(&self.app, "POST", uri, auth, Some((content_type, bytes))).await
    }

    async fn join(&self, role: &str) -> User {
        let email = format!("{role}@x.test");
        let invite = json!({ "email": email, "role": role });
        let invited = self.go("POST", "/api/v1/members/invitations", invite).await;
        let token = invited.is(201)["token"].clone();
        let user = User::register(&self.app, &email).await;
        let accept = json!({ "token": token });
        user.go("POST", "/api/v1/invitations/accept", accept)
            .await
            .is(200);
        let switch = json!({ "organization_id": self.org });
        let reply = user
            .go("POST", "/api/v1/auth/switch-organization", switch)
            .await;
        User::from_reply(&self.app, &reply)
    }
}

fn body_of(value: &Value) -> Option<(&'static str, Vec<u8>)> {
    Some((JSON, value.to_string().into_bytes()))
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    (cookie, csrf): (&str, &str),
    body: Option<(&str, Vec<u8>)>,
) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    if !cookie.is_empty() {
        builder = builder.header(header::COOKIE, cookie);
    }
    if !csrf.is_empty() {
        builder = builder.header("x-csrf-token", csrf);
    }
    let request = match body {
        Some((content_type, bytes)) => builder
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(bytes)),
        None => builder.body(Body::empty()),
    };
    let response = app.clone().oneshot(request.unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let cookies = response.headers().get_all(header::SET_COOKIE).iter();
    let cookies = cookies.map(|v| v.to_str().unwrap().to_string()).collect();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Reply {
        status,
        cookies,
        body,
        text,
    }
}

struct Invoice {
    number: String,
    date: (u16, u8, u8),
    client: &'static str,
    amounts: [f64; 4],
    lines: Vec<&'static str>,
}

fn invoice(number: &str, date: (u16, u8, u8), client: &'static str, amounts: [f64; 4]) -> Invoice {
    let number = number.into();
    let lines = vec![WORK];
    Invoice {
        number,
        date,
        client,
        amounts,
        lines,
    }
}

fn export(invoices: &[Invoice], extra: usize) -> Vec<u8> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    let date = Format::new().set_num_format("yyyy-mm-dd");
    for (column, name) in HEADERS.split('|').enumerate() {
        sheet.write_string(0, column as u16, name).unwrap();
    }
    let mut seed: u64 = 7;
    for (index, invoice) in invoices.iter().enumerate() {
        let row = index as u32 + 1;
        let (year, month, day) = invoice.date;
        let moment = ExcelDateTime::from_ymd(year, month, day).unwrap();
        sheet.write_string(row, 0, &invoice.number).unwrap();
        sheet.write_string(row, 1, "Verzonden").unwrap();
        let written = sheet.write_datetime_with_format(row, 2, &moment, &date);
        written.unwrap();
        for (column, value) in [4, 5, 6, 19].into_iter().zip(invoice.amounts) {
            sheet.write_number(row, column, value).unwrap();
        }
        sheet
            .write_string(row, 7, invoice.lines.join("\n"))
            .unwrap();
        let [number, company, name, email, postal, country]: [&str; 6] = invoice
            .client
            .split('|')
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let texts = [
            number,
            company,
            name,
            email,
            "Teststraat 1",
            postal,
            "Teststad",
            country,
        ];
        for (offset, value) in texts.into_iter().enumerate() {
            sheet.write_string(row, 8 + offset as u16, value).unwrap();
        }
        sheet.write_number(row, 17, 46_080.0).unwrap();
        let noise: String = (0..extra)
            .map(|_| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                char::from(b'!' + ((seed >> 33) % 94) as u8)
            })
            .collect();
        sheet.write_string(row, 20, noise).unwrap();
    }
    book.save_to_buffer().unwrap()
}

const WORK: &str =
    "2x | Werk | € 100,00 p.st. | € 200,00 excl. btw | Btw: hoog (21%) | € 242,00 incl. btw";
const K1: &str = "k1001|Alfa Test BV|Ann Test|k1001@example.test|9723|Nederland";

fn invoices() -> Vec<Invoice> {
    let mut partial = invoice(
        "2026010002",
        (2026, 1, 6),
        "k1002|Bravo Test Ltd||k1002@example.test|D02 X285|Ierland",
        [3000.0, 3630.0, 630.0, 0.0],
    );
    partial.lines = vec![
        "2x | Ontwerp | € 3.000,00 p.st. | € 6.000,00 excl. btw | Btw: hoog (21%) | € 7.260,00 incl. btw",
    ];
    let client = "k1003||Cas Test|k1003@example.test|1000|België";
    let mut discount = invoice(
        "2026010003",
        (2026, 1, 7),
        client,
        [150.0, 181.5, 31.5, 100.0],
    );
    discount.lines.push(
        "Herstelkorting | € -50,00 p.st. | € -50,00 excl. btw | Btw: hoog (21%) | € -60,50 incl. btw",
    );
    let client = "k1001|Alfa Test BV|Ann Test|new@example.test|9723|Nederland";
    let mut rounding = invoice(
        "2026010004",
        (2026, 2, 1),
        client,
        [200.01, 242.01, 42.0, 0.0],
    );
    rounding
        .lines
        .push("1.0x | € 0,01 p.st. | € 0,01 excl. btw | Btw: hoog (21%) | € 0,01 incl. btw");
    let paid = invoice("2026010001", (2026, 1, 5), K1, [200.0, 242.0, 42.0, 242.0]);
    vec![paid, partial, discount, rounding]
}

async fn count(db: &Db, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    sqlx::query_scalar(&sql).fetch_one(db.pool()).await.unwrap()
}

fn actions(report: &Value, part: &str) -> Vec<String> {
    let plans = report[part].as_array().unwrap();
    plans
        .iter()
        .map(|p| p["action"].as_str().unwrap().to_string())
        .collect()
}

async fn next_invoice(owner: &User) -> String {
    let numbering = owner.go("GET", "/api/v1/numbering", Value::Null).await;
    let series = numbering.is(200)["series"].as_array().unwrap().clone();
    let invoice = series.iter().find(|s| s["kind"] == "invoice").unwrap();
    invoice["next_number"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn e7_a_fictional_export_imports_end_to_end() {
    let test_db = TestDb::create().await.unwrap();
    let db = test_db.db();
    let app = app(db);
    let owner = User::register(&app, "ann@x.test").await;
    let next = next_invoice(&owner).await;
    assert!(next.starts_with("F-") && next.ends_with("-0001"), "{next}");
    let file = export(&invoices(), 0);
    let report = owner.upload(DRY_RUN, XLSX, file.clone()).await;
    let report = report.is(200).clone();
    assert_eq!(report["source"], "rompslomp_xlsx");
    assert_eq!(actions(&report, "clients"), ["create"; 3]);
    assert_eq!(actions(&report, "documents"), ["create"; 4]);
    assert_eq!(report["errors"], json!([]));
    let opening = json!({ "count": 2, "total": "342.00" });
    assert_eq!(report["counts"]["opening_balances"], opening);
    let warnings = report["warnings"].as_array().unwrap();
    let dropped: Vec<&Value> = warnings
        .iter()
        .filter(|w| w["code"] == "dropped_invalid")
        .collect();
    let expected = json!({ "code": "dropped_invalid", "external_id": "k1001",
                           "field": "address.postal_code", "ours": "", "theirs": "9723" });
    assert_eq!(dropped, [&expected]);
    let mismatched = warnings.iter().filter(|w| w["code"] == "totals_mismatch");
    let ids: Vec<&Value> = mismatched.map(|w| &w["external_id"]).collect();
    assert_eq!(ids, [&json!("invoice-2026010002"); 3]);
    for table in [
        "clients",
        "documents",
        "import_refs",
        "import_runs",
        "payments",
    ] {
        assert_eq!(count(db, table).await, 0, "{table}");
    }
    let committed = owner.upload(COMMIT, XLSX, file.clone()).await;
    let committed = committed.is(201).clone();
    assert!(committed["run_id"].is_string());
    let counts = &committed["report"]["counts"];
    assert_eq!(counts["clients"]["create"], 3);
    assert_eq!(counts["documents"]["create"], 4);
    assert_eq!(
        (&counts["opening_balances"], count(db, "payments").await),
        (&opening, 2)
    );
    let clients = owner.go("GET", "/api/v1/clients", Value::Null).await;
    let clients = clients.is(200)["clients"].as_array().unwrap().clone();
    let alfa = clients
        .iter()
        .find(|c| c["name"] == "Alfa Test BV")
        .unwrap();
    assert_eq!(alfa["address"]["postal_code"], Value::Null);
    assert_eq!(alfa["address"]["country_code"], "NL");
    assert_eq!(alfa["email"], "new@example.test");
    assert_eq!(clients.len(), 3);
    let documents = &committed["report"]["documents"];
    let mut numbers = Vec::new();
    for (index, plan) in documents.as_array().unwrap().iter().enumerate() {
        let uri = format!("/api/v1/documents/{}", plan["target_id"].as_str().unwrap());
        let view = owner.go("GET", &uri, Value::Null).await;
        let view = view.is(200).clone();
        assert_eq!(view["status"], "imported", "{index}");
        numbers.push(view["number"].as_str().unwrap().to_string());
        if index == 1 {
            let source = json!({ "tax_exclusive": "3000.00", "vat_total": "630.00",
                                 "payable": "3630.00" });
            assert_eq!(view["source_totals"], source);
            assert_eq!(view["totals"]["tax_exclusive"], "6000.00");
            assert_eq!(view["totals"]["payable"], "7260.00");
        }
        if index == 2 {
            assert_eq!(view["lines"][1]["unit_price"], "-50");
            assert_eq!(view["lines"][1]["description"], "Herstelkorting");
        }
        if index == 3 {
            assert_eq!(view["lines"][1]["description"], "");
            assert_eq!(view["source_totals"]["payable"], "242.01");
        }
    }
    let expected = ["2026010001", "2026010002", "2026010003", "2026010004"];
    assert_eq!(numbers, expected);
    let sql = "SELECT number, source_status FROM documents ORDER BY number";
    let stored: Vec<(String, String)> = sqlx::query_as(sql).fetch_all(db.pool()).await.unwrap();
    let statuses: Vec<&str> = stored.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(statuses, ["paid", "unpaid", "partially_paid", "unpaid"]);
    let again = owner.upload(COMMIT, XLSX, file).await;
    let again = again.is(201).clone();
    assert_eq!(
        actions(&again["report"], "clients"),
        ["already_imported"; 3]
    );
    assert_eq!(
        actions(&again["report"], "documents"),
        ["already_imported"; 4]
    );
    assert_eq!(next_invoice(&owner).await, next);
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e3_e6_bad_files_record_errors_and_manual_documents() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    for uri in [DRY_RUN, COMMIT] {
        let random = owner
            .upload(uri, XLSX, b"PK\x03\x04 not really".to_vec())
            .await;
        random.fails(422, "validation_failed");
        let field = json!([{ "field": "file", "code": "invalid_file",
                             "message": "The file is not a readable xlsx workbook" }]);
        assert_eq!(random.body["error"]["fields"], field);
    }
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    for (column, name) in HEADERS
        .split("|")
        .filter(|h| *h != "Factuurregels")
        .enumerate()
    {
        sheet.write_string(0, column as u16, name).unwrap();
    }
    let missing = owner
        .upload(DRY_RUN, XLSX, book.save_to_buffer().unwrap())
        .await;
    missing.fails(422, "validation_failed");
    let code = &missing.body["error"]["fields"][0]["code"];
    assert_eq!(code, "missing_column:Factuurregels");
    let mut lost = invoices();
    lost.truncate(2);
    lost[1].client = "k1002|Bravo Test Ltd||k1002@example.test|D02 X285|Atlantis";
    lost[0]
        .lines
        .push("1x | Uren | € 1,00 uur | € 1,00 excl. btw | Btw: hoog (21%) | € 1,21 incl. btw");
    let file = export(&lost, 0);
    let report = owner.upload(DRY_RUN, XLSX, file.clone()).await;
    let report = report.is(200).clone();
    assert_eq!(actions(&report, "clients"), ["create", "error"]);
    assert_eq!(actions(&report, "documents"), ["error", "error"]);
    let errors = report["errors"].as_array().unwrap().iter();
    let text = |e: &Value, key: &str| e[key].as_str().unwrap().to_string();
    let errors: Vec<[String; 3]> = errors
        .map(|e| [text(e, "external_id"), text(e, "field"), text(e, "code")])
        .collect();
    let expected = [
        ["invoice-2026010002", "client_external_id", "unknown_client"],
        ["k1002", "address.country_code", "unknown_country"],
        ["invoice-2026010001", "lines[1].unit", "unsupported_unit"],
    ];
    assert_eq!(errors, expected.map(|e| e.map(String::from)));
    assert_eq!(report["counts"]["documents"]["error"], 2);
    owner
        .upload(COMMIT, XLSX, file)
        .await
        .fails(409, "import_has_errors");
    assert_eq!(count(test_db.db(), "clients").await, 0);
    let client = json!({ "kind": "company", "name": "Delta Test BV" });
    let client = owner.go("POST", "/api/v1/clients", client).await;
    let header = json!({ "client_id": client.is(201)["id"] });
    let create = json!({ "kind": "invoice", "header": header });
    let created = owner.go("POST", "/api/v1/documents", create).await;
    let uri = format!(
        "/api/v1/documents/{}",
        created.is(201)["id"].as_str().unwrap()
    );
    let view = owner.go("GET", &uri, Value::Null).await;
    let view = view.is(200);
    assert_eq!(view["source_totals"], Value::Null);
    assert!(view.as_object().unwrap().contains_key("source_totals"));
    test_db.drop_db().await.unwrap();
}

#[tokio::test]
async fn e8_media_type_csrf_permissions_and_size() {
    let test_db = TestDb::create().await.unwrap();
    let app = app(test_db.db());
    let owner = User::register(&app, "ann@x.test").await;
    let file = export(&invoices(), 0);
    for uri in [DRY_RUN, COMMIT] {
        for wrong in [JSON, "text/csv", ""] {
            let refused = owner.upload(uri, wrong, file.clone()).await;
            refused.fails(415, "unsupported_media_type");
        }
        let auth = (owner.cookie.as_str(), "");
        let body = Some((XLSX, file.clone()));
        send(&app, "POST", uri, auth, body)
            .await
            .fails(403, "csrf_failed");
    }
    let charset = format!("{XLSX}; charset=binary");
    owner.upload(DRY_RUN, &charset, file.clone()).await.is(200);
    let bookkeeper = owner.join("bookkeeper").await;
    for uri in [DRY_RUN, COMMIT] {
        let denied = bookkeeper.upload(uri, XLSX, file.clone()).await;
        denied.fails(403, "permission_denied");
    }
    let many = |rows: usize| {
        let invoice = |index: usize| Invoice {
            number: format!("2026{index:06}"),
            ..invoices().remove(0)
        };
        export(&(0..rows).map(invoice).collect::<Vec<_>>(), 30_000)
    };
    let one = many(1).len();
    let per_row = many(2).len() - one;
    let rows = (LIMIT - one) / per_row;
    let large = many(rows);
    assert!(large.len() <= LIMIT, "{}", large.len());
    assert!(large.len() > LIMIT - 3 * per_row, "{}", large.len());
    let accepted = owner.upload(DRY_RUN, XLSX, large).await;
    let accepted = accepted.is(200);
    assert_eq!(accepted["counts"]["documents"]["create"], rows);
    let over = owner.upload(DRY_RUN, XLSX, vec![0; LIMIT + 1]).await;
    over.fails(413, "payload_too_large");
    test_db.drop_db().await.unwrap();
}
