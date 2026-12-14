use super::*;
use serde_json::json;

const KINDS: [(DocumentKind, &str); 3] = [
    (DocumentKind::Quote, "quote"),
    (DocumentKind::Invoice, "invoice"),
    (DocumentKind::CreditNote, "credit_note"),
];

const STATUSES: [(DocumentStatus, &str); 6] = [
    (DocumentStatus::Draft, "draft"),
    (DocumentStatus::Sent, "sent"),
    (DocumentStatus::Accepted, "accepted"),
    (DocumentStatus::Declined, "declined"),
    (DocumentStatus::Issued, "issued"),
    (DocumentStatus::Imported, "imported"),
];

const RELATIONS: [(DocumentRelation, &str); 2] = [
    (DocumentRelation::ConvertedFrom, "converted_from"),
    (DocumentRelation::Credits, "credits"),
];

fn internal(noun: &str, text: &str) -> AppError {
    AppError::Internal(format!("unknown {noun} {text:?}"))
}

#[test]
fn every_kind_round_trips() {
    assert_eq!(
        DocumentKind::ALL.to_vec(),
        KINDS.map(|(kind, _)| kind).to_vec()
    );
    for (kind, text) in KINDS {
        assert_eq!(kind.as_str(), text);
        assert_eq!(DocumentKind::parse(text), Some(kind));
        assert_eq!(DocumentKind::stored(text), Ok(kind));
        assert_eq!(DocumentKind::try_from(text.to_string()), Ok(kind));
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(text));
        let parsed: DocumentKind = serde_json::from_value(json!(text)).unwrap();
        assert_eq!(parsed, kind);
    }
}

#[test]
fn every_status_round_trips() {
    let all = STATUSES.map(|(status, _)| status).to_vec();
    assert_eq!(DocumentStatus::ALL.to_vec(), all);
    for (status, text) in STATUSES {
        assert_eq!(status.as_str(), text);
        assert_eq!(DocumentStatus::parse(text), Some(status));
        assert_eq!(DocumentStatus::stored(text), Ok(status));
        assert_eq!(DocumentStatus::try_from(text.to_string()), Ok(status));
        assert_eq!(serde_json::to_value(status).unwrap(), json!(text));
        let parsed: DocumentStatus = serde_json::from_value(json!(text)).unwrap();
        assert_eq!(parsed, status);
    }
}

#[test]
fn every_relation_round_trips() {
    let all = RELATIONS.map(|(relation, _)| relation).to_vec();
    assert_eq!(DocumentRelation::ALL.to_vec(), all);
    for (relation, text) in RELATIONS {
        assert_eq!(relation.as_str(), text);
        assert_eq!(DocumentRelation::parse(text), Some(relation));
        assert_eq!(DocumentRelation::stored(text), Ok(relation));
        assert_eq!(DocumentRelation::try_from(text.to_string()), Ok(relation));
        assert_eq!(serde_json::to_value(relation).unwrap(), json!(text));
        let parsed: DocumentRelation = serde_json::from_value(json!(text)).unwrap();
        assert_eq!(parsed, relation);
    }
}

#[test]
fn unknown_texts_are_internal_errors() {
    for bad in [
        "",
        "other",
        "Quote",
        " draft",
        "credit-note",
        "CREDITS",
        "paid",
    ] {
        assert_eq!(DocumentKind::parse(bad), None, "{bad}");
        assert_eq!(DocumentStatus::parse(bad), None, "{bad}");
        assert_eq!(DocumentRelation::parse(bad), None, "{bad}");
        assert_eq!(
            DocumentKind::stored(bad),
            Err(internal("document kind", bad))
        );
        assert_eq!(
            DocumentStatus::try_from(bad.to_string()),
            Err(internal("document status", bad))
        );
        assert_eq!(
            DocumentRelation::stored(bad),
            Err(internal("document relation", bad))
        );
        assert!(serde_json::from_value::<DocumentStatus>(json!(bad)).is_err());
    }
    let error = DocumentStatus::stored("paid").unwrap_err();
    assert_eq!(error.code(), "internal");
    assert_eq!(error.status_code(), 500);
}

#[test]
fn each_kind_lists_the_statuses_it_may_have() {
    use DocumentStatus::{Accepted, Declined, Draft, Imported, Issued, Sent};
    assert_eq!(
        DocumentKind::Quote.statuses(),
        [Draft, Sent, Accepted, Declined, Imported]
    );
    assert_eq!(DocumentKind::Invoice.statuses(), [Draft, Issued, Imported]);
    assert_eq!(
        DocumentKind::CreditNote.statuses(),
        [Draft, Issued, Imported]
    );
}

#[test]
fn the_enums_are_named_schemas() {
    assert_eq!(<DocumentKind as ToSchema>::name(), "DocumentKind");
    assert_eq!(<DocumentStatus as ToSchema>::name(), "DocumentStatus");
    assert_eq!(<DocumentRelation as ToSchema>::name(), "DocumentRelation");
}
