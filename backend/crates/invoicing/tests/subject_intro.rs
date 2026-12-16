#![cfg(test)]

use credit_world::{World, code, credit, issue, s, two_lines};
use documents::{Document, HeaderInput, UpdateHeader};
use invoicing::{AcceptQuote, ConvertQuote, SendQuote};
use sqlx::types::Uuid;

#[path = "support/credit_world.rs"]
pub mod credit_world;

const SUBJECT: &str = "Huisstijl en drukwerk najaar";
const INTRO: &str = "Zoals afgesproken:\nontwerp en drukwerk.";

type Stored = (Option<String>, Option<String>);

fn texts(document: &Document) -> (Option<&str>, Option<&str>) {
    (document.subject.as_deref(), document.intro.as_deref())
}

impl World {
    fn opened(&self) -> HeaderInput {
        HeaderInput {
            subject: s(SUBJECT),
            intro: s(INTRO),
            ..self.header()
        }
    }

    async fn stored(&self, id: Uuid) -> Stored {
        let sql = "SELECT subject, intro FROM documents WHERE id = $1";
        let query = sqlx::query_as(sql).bind(id);
        query.fetch_one(self.db().pool()).await.unwrap()
    }

    async fn rewrite(&self, document: &Document) -> &'static str {
        let update = UpdateHeader {
            id: document.id,
            expected_version: document.version,
            header: HeaderInput {
                subject: s("Ander onderwerp"),
                intro: s("Andere tekst"),
                ..self.header()
            },
        };
        code(self.run(update).await)
    }

    async fn raw_update(&self, id: Uuid, column: &str) -> String {
        let sql = format!("UPDATE documents SET {column} = 'Ander' WHERE id = $1");
        let mut tx = self.db().tenant_tx(self.org).await.unwrap();
        let error = sqlx::query(&sql)
            .bind(id)
            .execute(tx.conn())
            .await
            .unwrap_err();
        let found = error.as_database_error().unwrap();
        found.code().unwrap_or_default().to_string()
    }

    async fn accepted_quote(&self) -> Document {
        let draft = self.draft("quote", self.opened(), &two_lines()).await;
        let send = SendQuote {
            id: draft.id,
            expected_version: draft.version,
            issue_date: s("2026-03-02"),
            valid_days: None,
        };
        let sent = self.run(send).await.unwrap();
        let accept = AcceptQuote {
            id: sent.id,
            expected_version: sent.version,
            signer_name: "Ann Example".into(),
            signer_email: None,
            include_optional: None,
            quantities: None,
            allow_expired: Some(true),
        };
        self.run(accept).await.unwrap()
    }
}

#[tokio::test]
async fn r5_an_issued_invoice_keeps_its_subject_and_intro() {
    let w = World::new().await;
    let draft = w.draft("invoice", w.opened(), &two_lines()).await;
    let invoice = w.run(issue(&draft, "2026-03-02")).await.unwrap();
    assert_eq!(texts(&invoice), (Some(SUBJECT), Some(INTRO)));
    assert_eq!(w.rewrite(&invoice).await, "not_editable");
    for column in ["subject", "intro"] {
        assert_eq!(w.raw_update(invoice.id, column).await, "P0001", "{column}");
    }
    assert_eq!(w.stored(invoice.id).await, (s(SUBJECT), s(INTRO)));
    let again = w.get(invoice.id).await;
    assert_eq!(texts(&again), (Some(SUBJECT), Some(INTRO)));
    assert_eq!(again.version, invoice.version);
    w.drop().await;
}

#[tokio::test]
async fn r5_a_sent_quote_keeps_its_subject_and_intro() {
    let w = World::new().await;
    let draft = w.draft("quote", w.opened(), &two_lines()).await;
    let send = SendQuote {
        id: draft.id,
        expected_version: draft.version,
        issue_date: s("2026-03-02"),
        valid_days: None,
    };
    let sent = w.run(send).await.unwrap();
    assert_eq!(texts(&sent), (Some(SUBJECT), Some(INTRO)));
    assert_eq!(w.rewrite(&sent).await, "not_editable");
    for column in ["subject", "intro"] {
        assert_eq!(w.raw_update(sent.id, column).await, "P0001", "{column}");
    }
    assert_eq!(w.stored(sent.id).await, (s(SUBJECT), s(INTRO)));
    w.drop().await;
}

#[tokio::test]
async fn r6_a_converted_quote_passes_on_its_subject_and_intro() {
    let w = World::new().await;
    let quote = w.accepted_quote().await;
    let convert = ConvertQuote {
        id: quote.id,
        expected_version: quote.version,
        include_optional: None,
        quantities: None,
    };
    let invoice = w.run(convert).await.unwrap();
    assert_eq!(texts(&invoice), (Some(SUBJECT), Some(INTRO)));
    assert_eq!(w.stored(invoice.id).await, (s(SUBJECT), s(INTRO)));
    w.drop().await;
}

#[tokio::test]
async fn r6_a_credit_note_takes_the_subject_but_not_the_intro() {
    let w = World::new().await;
    let draft = w.draft("invoice", w.opened(), &two_lines()).await;
    let invoice = w.run(issue(&draft, "2026-03-02")).await.unwrap();
    let note = w.run(credit(&invoice)).await.unwrap();
    assert_eq!(texts(&note), (Some(SUBJECT), None));
    assert_eq!(w.stored(note.id).await, (s(SUBJECT), None));
    w.drop().await;
}
