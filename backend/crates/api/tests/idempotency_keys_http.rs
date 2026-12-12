#![cfg(test)]

use idempotency::{NO, User, World, invoice, payment, send};
use serde_json::json;
use sha2::{Digest, Sha256};

#[path = "support/idempotency.rs"]
pub mod idempotency;

#[tokio::test]
async fn r7_invalid_and_unsupported_keys_are_refused() {
    let w = World::new().await;
    let (ann, uri) = (&w.ann, w.payable().await);
    let body = payment("1.00").to_string();
    let long = "k".repeat(256);
    let invalid = [
        &b""[..],
        b"two words",
        b"tab\tkey",
        &[0xC3, 0xA9],
        long.as_bytes(),
    ];
    for key in invalid {
        let reply = send(&ann.app, ann.request("POST", &uri, Some(key), &body)).await;
        reply.fails(400, "idempotency_key_invalid");
    }
    w.pay(&uri, Some(&"~".repeat(255)), "1.00").await.ok(201);
    w.pay(&uri, Some("!"), "1.00").await.ok(201);
    let unsupported = [
        ("POST", "/api/v1/auth/login"),
        ("POST", "/api/v1/auth/logout"),
        ("POST", "/api/v1/auth/passkey/start"),
        ("POST", "/api/v1/account/reauth"),
        ("POST", "/api/v1/account/reauth/passkey/start"),
        ("POST", "/api/v1/account/passkeys/register/finish"),
        ("PUT", "/api/v1/account/password"),
        ("PUT", "/api/v1/account/locale"),
        ("POST", "/api/v1/account/mfa/totp"),
        ("PATCH", "/api/v1/account/passkeys/none"),
        ("DELETE", "/api/v1/account/sessions/none"),
        ("POST", "/api/v1/invitations/accept"),
    ];
    for (method, path) in unsupported {
        let reply = ann.go(method, path, Some("auth-1"), json!({})).await;
        reply.fails(400, "idempotency_not_supported");
    }
    let out = User {
        cookie: String::new(),
        ..ann.clone()
    };
    for key in ["out-1", ""] {
        let reply = out.go("POST", &uri, Some(key), payment("1.00")).await;
        reply.fails(401, "unauthorized");
    }
    let forged = User {
        csrf: "forged".into(),
        ..ann.clone()
    };
    let reply = forged.go("POST", &uri, Some("csrf-1"), payment("1.00"));
    reply.await.fails(403, "csrf_failed");
    ann.go("GET", &uri, Some(" "), NO).await.ok(200);
    let oversized = format!("\"{}\"", "x".repeat(1_048_576));
    let request = ann.request("POST", &uri, Some(b"big"), &oversized);
    send(&ann.app, request)
        .await
        .fails(413, "payload_too_large");
    assert_eq!(w.keys().await, 2);
    assert_eq!(w.payments().await, 2);
    w.drop().await;
}

#[tokio::test]
async fn r7_e4_keys_are_scoped_per_user_and_per_tenant() {
    let w = World::new().await;
    let bob = User::register(&w.ann.app, "bob@example.com", "Fictional Rivals").await;
    let join = "INSERT INTO memberships (organization_id, user_id, role) \
                SELECT $1::uuid, user_id, 'admin' FROM memberships \
                WHERE organization_id = $2::uuid";
    let query = sqlx::query(join).bind(&w.ann.org).bind(&bob.org);
    query.execute(w.db().pool()).await.unwrap();
    let bob_at_ann = bob.switch(&w.ann.org).await;
    let uri = w.payable().await;
    let by_ann = w.pay(&uri, Some("shared"), "2.00").await;
    let by_bob = bob_at_ann.go("POST", &uri, Some("shared"), payment("2.00"));
    assert_ne!(by_ann.ok(201)["id"], by_bob.await.ok(201)["id"]);
    let id = invoice(w.db(), &bob.org, true).await;
    let home = format!("/api/v1/documents/{id}/payments");
    let bob_home = bob_at_ann.switch(&bob.org).await;
    let by_bob = bob_home.go("POST", &home, Some("shared"), payment("2.00"));
    by_bob.await.ok(201);
    assert_eq!(w.payments().await, 3);
    let tenants = "SELECT count(DISTINCT tenant_id) FROM idempotency_keys WHERE key = 'shared'";
    assert_eq!(w.count(tenants).await, 2);
    let users = "SELECT count(DISTINCT user_id) FROM idempotency_keys WHERE key = 'shared'";
    assert_eq!(w.count(users).await, 2);
    w.drop().await;
}

#[tokio::test]
async fn e2_an_expired_claim_without_effect_is_taken_over() {
    let w = World::new().await;
    let uri = w.payable().await;
    let body = payment("3.00").to_string();
    let print: [u8; 32] = Sha256::digest(format!("POST\n{uri}\n{body}")).into();
    let sql = "INSERT INTO idempotency_keys (tenant_id, user_id, key, fingerprint, status, \
               locked_until) SELECT organization_id, user_id, 'crashed', $1, 'in_progress', \
               now() - interval '1 second' FROM memberships";
    let query = sqlx::query(sql).bind(print.as_slice());
    query.execute(w.db().pool()).await.unwrap();
    let request = w.ann.request("POST", &uri, Some(b"crashed"), &body);
    send(&w.ann.app, request).await.ok(201);
    assert_eq!(w.payments().await, 1);
    w.completed("crashed", "payments.record", 201).await;
    let sql = "SELECT fingerprint FROM idempotency_keys WHERE locked_until > now()";
    let kept: Vec<u8> = sqlx::query_scalar(sql)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(kept, print);
    w.drop().await;
}

#[tokio::test]
async fn e3_an_expired_claim_with_effect_reports_the_audit_id() {
    let w = World::new().await;
    let uri = w.payable().await;
    w.pay(&uri, Some("lost"), "4.00").await.ok(201);
    let sql = "UPDATE idempotency_keys SET status = 'in_progress', response_status = NULL, \
               response_headers = NULL, response_body = NULL, \
               locked_until = now() - interval '1 second' WHERE key = $1";
    w.system(sql, "lost").await;
    let reply = w.pay(&uri, Some("lost"), "4.00").await;
    reply.fails(409, "idempotency_outcome_unknown");
    let recorded = w.audit_id("payments.record").await;
    assert_eq!(reply.body["error"]["audit_id"], recorded);
    let other = w.pay(&uri, Some("lost"), "5.00").await;
    other.fails(422, "idempotency_key_reused");
    assert_eq!(other.body["error"].get("audit_id"), None);
    let sql = "UPDATE idempotency_keys SET status = 'completed', response_status = 201 \
               WHERE key = $1";
    w.system(sql, "lost").await;
    let reply = w.pay(&uri, Some("lost"), "4.00").await;
    reply.fails(409, "idempotency_replay_unavailable");
    assert_eq!(w.payments().await, 1);
    w.drop().await;
}
