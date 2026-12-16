#![cfg(test)]

use documents::{Document, DocumentStatus, LineInput};
use invoicing::{AcceptQuote, ConvertQuote};
use sqlx::types::Uuid;

#[path = "support/acceptance_world.rs"]
pub mod support;

use support::{World, accept, code, convert, fields, flyers, optional, pick, posters, refusal};

fn offer() -> Vec<LineInput> {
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

fn shown(line: &documents::DocumentLine) -> (&str, &str, &str) {
    (
        line.description.as_str(),
        line.quantity.as_str(),
        line.net.as_str(),
    )
}

fn names(invoice: &Document) -> Vec<(&str, &str, &str)> {
    invoice.lines.iter().map(shown).collect()
}

async fn chosen(w: &World) -> (Document, Vec<Uuid>) {
    let quote = w.sent(&offer()).await;
    let id = ids(&quote);
    let command = AcceptQuote {
        include_optional: Some(vec![id[3]]),
        quantities: Some(vec![pick(id[0], "1000"), pick(id[1], "500")]),
        ..accept(&quote)
    };
    (w.run(command).await.unwrap(), id)
}

#[tokio::test]
async fn converting_without_choices_uses_the_recorded_ones() {
    let w = World::new().await;
    let (quote, _) = chosen(&w).await;
    let invoice = w.run(convert(&quote)).await.unwrap();
    let expected = [
        ("Posters", "1000", "135.00"),
        ("Flyers", "500", "400.00"),
        ("Rush", "1", "25.00"),
    ];
    assert_eq!(names(&invoice), expected);
    let record = quote.acceptance.unwrap();
    assert_eq!(invoice.totals, record.totals.totals);
    assert_eq!(invoice.optional_lines_net, record.totals.optional_net);
    assert_eq!(invoice.totals.payable, "609.84");
    w.drop().await;
}

#[tokio::test]
async fn differing_choices_are_refused() {
    let w = World::new().await;
    let (quote, id) = chosen(&w).await;
    let differing = [
        (Some(vec![]), None),
        (Some(vec![id[2]]), None),
        (Some(vec![id[2], id[3]]), None),
        (None, Some(vec![])),
        (None, Some(vec![pick(id[0], "500")])),
        (None, Some(vec![pick(id[0], "1000"), pick(id[1], "1000")])),
        (Some(vec![id[3]]), Some(vec![pick(id[1], "500")])),
    ];
    for (include_optional, quantities) in differing {
        let command = ConvertQuote {
            include_optional,
            quantities,
            ..convert(&quote)
        };
        let result = w.run(command).await;
        assert_eq!(code(result), "choices_differ_from_acceptance");
    }
    let command = ConvertQuote {
        quantities: Some(vec![pick(id[1], "750")]),
        ..convert(&quote)
    };
    let invalid = w.run(command).await;
    assert_eq!(
        fields(invalid),
        refusal("quantities", "quantity_not_offered")
    );
    assert_eq!(w.converted(quote.id).await, 0);
    w.drop().await;
}

#[tokio::test]
async fn equal_choices_are_converted() {
    let w = World::new().await;
    let (quote, id) = chosen(&w).await;
    let command = ConvertQuote {
        include_optional: Some(vec![id[3], id[3]]),
        quantities: Some(vec![pick(id[1], "500.00"), pick(id[0], "1000")]),
        ..convert(&quote)
    };
    let invoice = w.run(command).await.unwrap();
    assert_eq!(invoice.totals, quote.acceptance.unwrap().totals.totals);
    let other = w.sent(&offer()).await;
    let accepted = w.run(accept(&other)).await.unwrap();
    let only = ConvertQuote {
        quantities: Some(vec![pick(ids(&other)[1], "250")]),
        ..convert(&accepted)
    };
    let invoice = w.run(only).await.unwrap();
    let expected = [("Posters", "500", "95.00"), ("Flyers", "250", "250.00")];
    assert_eq!(names(&invoice), expected);
    w.drop().await;
}

#[tokio::test]
async fn a_quote_accepted_without_a_record_converts_as_before() {
    let w = World::new().await;
    let quote = w.sent(&offer()).await;
    let id = ids(&quote);
    let sql = "UPDATE documents SET status = 'accepted', version = version + 1 WHERE id = $1";
    assert_eq!(w.sql(sql, quote.id).await, Ok(1));
    let loaded = documents::get_document(w.db(), w.org, quote.id)
        .await
        .unwrap();
    assert_eq!(
        (loaded.status, &loaded.acceptance),
        (DocumentStatus::Accepted, &None)
    );
    let command = ConvertQuote {
        include_optional: Some(vec![id[2]]),
        quantities: Some(vec![pick(id[1], "1000")]),
        ..convert(&loaded)
    };
    let invoice = w.run(command).await.unwrap();
    let expected = [
        ("Posters", "500", "95.00"),
        ("Flyers", "1000", "600.00"),
        ("Design", "1", "50.00"),
    ];
    assert_eq!(names(&invoice), expected);
    w.drop().await;
}
