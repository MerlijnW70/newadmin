#![cfg(test)]

use std::time::{Duration, Instant};

use kernel::{AppError, Code};
use peppol::participant::IDENTIFIER_INVALID;
use peppol::{
    ApError, CREDIT_NOTE_DOCUMENT_TYPE, INVOICE_DOCUMENT_TYPE, LOOKUP_TIMEOUT, MemoryAccessPoint,
    ParticipantId, PeppolLookup, PeppolReachability, Reachability, lookup_client, verdict,
};
use serde_json::json;
use tokio::time::timeout;

const AP_BUSY: Code = Code::new("ap_busy");
const AP_DOWN: Code = Code::new("ap_down");
const LISTED: &str = "iso6523-actorid-upis::0106:87654321";

fn unknown(participant: Option<&str>) -> PeppolLookup {
    PeppolLookup {
        participant: participant.map(String::from),
        reachability: PeppolReachability::Unknown,
        document_types: Vec::new(),
    }
}

fn registered() -> MemoryAccessPoint {
    let access_point = MemoryAccessPoint::new();
    let receiver = ParticipantId::parse("0106:87654321").unwrap();
    access_point.register(
        &receiver,
        &[INVOICE_DOCUMENT_TYPE, CREDIT_NOTE_DOCUMENT_TYPE],
    );
    access_point
}

#[test]
fn r4_the_timeout_is_five_seconds() {
    assert_eq!(LOOKUP_TIMEOUT, Duration::from_secs(5));
}

#[test]
fn r4_the_lookup_serializes_in_snake_case() {
    let lookup = PeppolLookup {
        participant: Some(LISTED.into()),
        reachability: PeppolReachability::NotRegistered,
        document_types: vec!["a".into()],
    };
    let expected = json!({
        "participant": LISTED,
        "reachability": "not_registered",
        "document_types": ["a"],
    });
    assert_eq!(serde_json::to_value(&lookup).unwrap(), expected);
    let names = [
        PeppolReachability::Reachable,
        PeppolReachability::NotRegistered,
        PeppolReachability::Unknown,
    ]
    .map(|reachability| serde_json::to_value(reachability).unwrap());
    assert_eq!(
        names,
        [
            json!("reachable"),
            json!("not_registered"),
            json!("unknown")
        ]
    );
}

#[tokio::test]
async fn r4_the_verdict_maps_each_answer() {
    let types = vec!["x".to_string()];
    let reachable = Ok(Ok(Reachability::Reachable {
        document_types: types.clone(),
    }));
    assert_eq!(verdict(reachable), (PeppolReachability::Reachable, types));
    let absent = Ok(Ok(Reachability::NotRegistered));
    assert_eq!(
        verdict(absent),
        (PeppolReachability::NotRegistered, Vec::new())
    );
    for error in [ApError::Retryable(AP_BUSY), ApError::Permanent(AP_DOWN)] {
        assert_eq!(
            verdict(Ok(Err(error))),
            (PeppolReachability::Unknown, Vec::new())
        );
    }
    let never = std::future::pending::<Result<Reachability, ApError>>();
    let elapsed = timeout(Duration::from_millis(1), never).await;
    assert_eq!(verdict(elapsed), (PeppolReachability::Unknown, Vec::new()));
}

#[tokio::test]
async fn e3_a_client_without_numbers_is_unknown() {
    let access_point = registered();
    let found = lookup_client(None, None, &access_point).await.unwrap();
    assert_eq!(found, unknown(None));
}

#[tokio::test]
async fn e3_a_registered_participant_is_reachable_with_its_document_types() {
    let access_point = registered();
    let found = lookup_client(Some("87654321"), Some("NL987654321B02"), &access_point);
    let expected = PeppolLookup {
        participant: Some(LISTED.into()),
        reachability: PeppolReachability::Reachable,
        document_types: vec![
            INVOICE_DOCUMENT_TYPE.into(),
            CREDIT_NOTE_DOCUMENT_TYPE.into(),
        ],
    };
    assert_eq!(found.await.unwrap(), expected);
}

#[tokio::test]
async fn r4_an_unlisted_participant_is_not_registered_and_vat_is_the_fallback() {
    let access_point = registered();
    let found = lookup_client(None, Some("NL987654321B02"), &access_point).await;
    let expected = PeppolLookup {
        participant: Some("iso6523-actorid-upis::9944:NL987654321B02".into()),
        reachability: PeppolReachability::NotRegistered,
        document_types: Vec::new(),
    };
    assert_eq!(found.unwrap(), expected);
}

#[tokio::test]
async fn r4_a_failing_access_point_is_unknown() {
    let access_point = registered();
    for error in [ApError::Retryable(AP_BUSY), ApError::Permanent(AP_DOWN)] {
        access_point.fail_lookup(error);
        let found = lookup_client(Some("87654321"), None, &access_point).await;
        assert_eq!(found.unwrap(), unknown(Some(LISTED)));
    }
}

#[tokio::test]
async fn r4_an_invalid_number_is_refused() {
    let access_point = registered();
    let refused = lookup_client(Some("123"), None, &access_point).await;
    let code = match refused {
        Err(AppError::Conflict { code, .. }) => Some(code),
        _ => None,
    };
    assert_eq!(code, Some(IDENTIFIER_INVALID));
}

#[tokio::test]
async fn e3_an_access_point_that_does_not_answer_is_unknown_after_the_timeout() {
    let access_point = registered();
    access_point.hang_lookups();
    let started = Instant::now();
    let found = lookup_client(Some("87654321"), None, &access_point).await;
    let waited = started.elapsed();
    assert_eq!(found.unwrap(), unknown(Some(LISTED)));
    assert!(waited >= LOOKUP_TIMEOUT);
    assert!(waited < Duration::from_secs(15));
}
