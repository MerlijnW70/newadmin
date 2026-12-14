#![cfg(test)]

pub mod support;

use clients::{
    AddContact, ArchiveClient, Contact, ContactInput, MakePrimaryContact, RemoveContact,
    UpdateContact, get_client, list_contacts,
};
use kernel::{AppError, MembershipRole as R};
use serde_json::{Value, json};
use sqlx::types::Uuid;
use support::{World, code, person};

type AuditRow = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<Uuid>,
    Value,
);

async fn audit(w: &World) -> Vec<AuditRow> {
    let sql = "SELECT command, outcome, error_code, subject_type, subject_id, input \
               FROM audit_log WHERE command LIKE 'contacts.%' ORDER BY id";
    sqlx::query_as(sql).fetch_all(w.db().pool()).await.unwrap()
}

fn update(contact: &Contact, input: ContactInput) -> UpdateContact {
    UpdateContact {
        id: contact.id,
        expected_version: contact.version,
        input,
    }
}

fn remove(contact: &Contact) -> RemoveContact {
    RemoveContact {
        id: contact.id,
        expected_version: contact.version,
    }
}

fn promote(contact: &Contact) -> MakePrimaryContact {
    MakePrimaryContact {
        id: contact.id,
        expected_version: contact.version,
    }
}

#[tokio::test]
async fn r3_the_first_contact_becomes_primary_and_every_change_is_audited() {
    let w = World::new().await;
    let client = w.client("Fictional Bakery BV", None).await;
    let raw = ContactInput {
        name: " Ann Example ".into(),
        job_title: Some(" Buyer ".into()),
        email: Some(" Ann@Example.COM ".into()),
        phone: Some(" +31 20 ".into()),
        receives_invoices: true,
        ..ContactInput::default()
    };
    let ann = w.add(&client, raw).await;
    assert_eq!(ann.client_id, client.id);
    assert_eq!(ann.name, "Ann Example");
    assert_eq!(ann.job_title.as_deref(), Some("Buyer"));
    assert_eq!(ann.email.as_deref(), Some("ann@example.com"));
    assert_eq!(ann.phone.as_deref(), Some("+31 20"));
    let flags = (ann.is_primary, ann.receives_invoices, ann.receives_quotes);
    assert_eq!(flags, (true, true, false));
    assert!(!ann.receives_reminders);
    assert_eq!(
        (ann.version, ann.created_at.as_str()),
        (1, ann.updated_at.as_str())
    );
    let bob = w.add(&client, person("Bob", None)).await;
    assert!(!bob.is_primary);
    let found = list_contacts(w.db(), w.org, client.id).await.unwrap();
    assert_eq!(found, [ann.clone(), bob.clone()]);
    let rows = audit(&w).await;
    let subject = (Some("client".to_string()), Some(client.id));
    let shapes: Vec<_> = rows
        .iter()
        .map(|r| (r.0.as_str(), r.1.as_str(), (r.3.clone(), r.4)))
        .collect();
    let added = ("contacts.add", "ok", subject.clone());
    assert_eq!(shapes, [added.clone(), added]);
    let stored = &rows[0].5;
    assert_eq!(stored["input"]["client_id"], json!(client.id));
    assert_eq!(stored["input"]["input"]["email"], "ann@example.com");
    assert_eq!(stored["output"], serde_json::to_value(&ann).unwrap());
    w.drop().await;
}

#[tokio::test]
async fn r3_archived_and_unknown_clients_take_no_contacts() {
    let w = World::new().await;
    let client = w.client("Fictional Mill BV", None).await;
    let archive = ArchiveClient {
        id: client.id,
        expected_version: client.version,
    };
    w.run(archive).await.unwrap();
    let add = |client_id| AddContact {
        client_id,
        input: person("Ann", None),
    };
    assert_eq!(code(w.run(add(client.id)).await), "already_archived");
    assert_eq!(w.run(add(Uuid::new_v4())).await, Err(AppError::NotFound));
    let count = "SELECT count(*) FROM client_contacts";
    let stored: i64 = sqlx::query_scalar(count)
        .fetch_one(w.db().pool())
        .await
        .unwrap();
    assert_eq!(stored, 0);
    let unknown = list_contacts(w.db(), w.org, Uuid::new_v4()).await;
    assert_eq!(unknown, Err(AppError::NotFound));
    w.drop().await;
}

#[tokio::test]
async fn r3_updates_check_the_version_and_e5_refuses_a_role_without_email() {
    let w = World::new().await;
    let client = w.client("Fictional Works", None).await;
    let ann = w.add(&client, person("Ann", Some("ann@example.com"))).await;
    let mut input = person("Ann Smith", Some("ann.smith@example.com"));
    input.receives_reminders = true;
    let changed = w.run(update(&ann, input.clone())).await.unwrap();
    assert_eq!((changed.version, changed.name.as_str()), (2, "Ann Smith"));
    assert_eq!(changed.email.as_deref(), Some("ann.smith@example.com"));
    assert!(changed.receives_reminders && changed.is_primary);
    assert_eq!(changed.created_at, ann.created_at);
    assert_eq!(code(w.run(update(&ann, input)).await), "stale_version");
    let cleared = w.run(update(&changed, person("Ann Smith", None))).await;
    assert_eq!(cleared.unwrap().email, None);
    let mut role = person("Ann Smith", Some("  "));
    role.receives_quotes = true;
    let refused = w.run(update(&ann, role.clone())).await.unwrap_err();
    let AppError::Validation { fields } = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(fields[0].code.as_str(), "contact_role_needs_email");
    let add = AddContact {
        client_id: client.id,
        input: role,
    };
    let AppError::Validation { fields } = w.run(add).await.unwrap_err() else {
        panic!()
    };
    assert_eq!(fields[0].field, "email");
    let ghost = UpdateContact {
        id: Uuid::new_v4(),
        ..update(&ann, person("Ghost", None))
    };
    assert_eq!(w.run(ghost).await, Err(AppError::NotFound));
    let rows = audit(&w).await;
    let errors: Vec<_> = rows
        .iter()
        .map(|r| (r.0.as_str(), r.2.as_deref()))
        .collect();
    let stale = ("contacts.update", Some("stale_version"));
    assert_eq!(errors[2], stale);
    assert_eq!(errors[3], ("contacts.update", None));
    w.drop().await;
}

#[tokio::test]
async fn r3_the_primary_contact_goes_last_and_moves_on_request() {
    let w = World::new().await;
    let client = w.client("Fictional Studio", None).await;
    let ann = w.add(&client, person("Ann", None)).await;
    let bob = w.add(&client, person("Bob", None)).await;
    let cas = w.add(&client, person("Cas", None)).await;
    let refused = w.run(remove(&ann)).await;
    assert_eq!(code(refused), "primary_contact_required");
    let promoted = w.run(promote(&cas)).await.unwrap();
    assert!(promoted.is_primary);
    assert_eq!(promoted.version, 2);
    assert_eq!(w.primaries(&client).await, ["Cas"]);
    let found = list_contacts(w.db(), w.org, client.id).await.unwrap();
    let names: Vec<_> = found.iter().map(|c| (c.name.as_str(), c.version)).collect();
    assert_eq!(names, [("Cas", 2), ("Ann", 2), ("Bob", 1)]);
    assert!(found.iter().skip(1).all(|c| !c.is_primary));
    assert_eq!(w.run(remove(&bob)).await.unwrap(), bob);
    assert_eq!(code(w.run(remove(&ann)).await), "stale_version");
    assert_eq!(code(w.run(promote(&ann)).await), "stale_version");
    let ann = found.into_iter().find(|c| c.name == "Ann").unwrap();
    assert_eq!(w.run(remove(&ann)).await.unwrap().id, ann.id);
    let only = list_contacts(w.db(), w.org, client.id).await.unwrap();
    assert_eq!(only, std::slice::from_ref(&promoted));
    assert_eq!(w.run(remove(&promoted)).await.unwrap(), promoted);
    assert_eq!(w.run(remove(&promoted)).await, Err(AppError::NotFound));
    assert_eq!(w.run(promote(&promoted)).await, Err(AppError::NotFound));
    let detail = get_client(w.db(), w.org, client.id).await.unwrap();
    assert_eq!(detail.contacts, Some(Vec::new()));
    let rows = audit(&w).await;
    let found: Vec<_> = rows
        .iter()
        .skip(3)
        .map(|r| (r.0.as_str(), r.2.as_deref()))
        .collect();
    let expected = [
        ("contacts.remove", Some("primary_contact_required")),
        ("contacts.make_primary", None),
        ("contacts.remove", None),
        ("contacts.remove", Some("stale_version")),
        ("contacts.make_primary", Some("stale_version")),
        ("contacts.remove", None),
        ("contacts.remove", None),
        ("contacts.remove", Some("not_found")),
        ("contacts.make_primary", Some("not_found")),
    ];
    assert_eq!(found, expected);
    w.drop().await;
}

#[tokio::test]
async fn e1_concurrent_moves_leave_exactly_one_primary() {
    let w = World::new().await;
    for round in 0..5 {
        let client = w.client(&format!("Fictional Shop {round}"), None).await;
        let ann = w.add(&client, person("Ann", None)).await;
        let bob = w.add(&client, person("Bob", None)).await;
        let cas = w.add(&client, person("Cas", None)).await;
        let (first, second) = tokio::join!(w.run(promote(&bob)), w.run(promote(&cas)));
        assert!(first.unwrap().is_primary && second.unwrap().is_primary);
        let primaries = w.primaries(&client).await;
        assert_eq!(primaries.len(), 1, "{primaries:?}");
        assert_ne!(primaries, std::slice::from_ref(&ann.name));
    }
    w.drop().await;
}

#[tokio::test]
async fn e2_contacts_of_another_tenant_are_invisible() {
    let w = World::new().await;
    let mine = w.client("Mine", None).await;
    let theirs = w
        .run_in(
            w.other,
            R::Owner,
            clients::CreateClient {
                input: support::client_input("Theirs"),
            },
        )
        .await
        .unwrap();
    let add = AddContact {
        client_id: theirs.id,
        input: person("Their Ann", None),
    };
    let hidden = w.run_in(w.other, R::Owner, add).await.unwrap();
    let foreign = AddContact {
        client_id: theirs.id,
        input: person("Intruder", None),
    };
    assert_eq!(w.run(foreign).await, Err(AppError::NotFound));
    let attempt = update(&hidden, person("Changed", None));
    assert_eq!(w.run(attempt).await, Err(AppError::NotFound));
    assert_eq!(w.run(remove(&hidden)).await, Err(AppError::NotFound));
    assert_eq!(w.run(promote(&hidden)).await, Err(AppError::NotFound));
    let listed = list_contacts(w.db(), w.org, theirs.id).await;
    assert_eq!(listed, Err(AppError::NotFound));
    assert_eq!(
        get_client(w.db(), w.org, theirs.id).await,
        Err(AppError::NotFound)
    );
    let own = get_client(w.db(), w.other, theirs.id).await.unwrap();
    assert_eq!(own.contacts, Some(vec![hidden.clone()]));
    let empty = get_client(w.db(), w.org, mine.id).await.unwrap();
    assert_eq!(empty.contacts, Some(Vec::new()));
    let sql = "SELECT count(*) FROM client_contacts WHERE organization_id = $1";
    let query = sqlx::query_scalar(sql).bind(w.other.as_uuid());
    let stored: i64 = query.fetch_one(w.db().pool()).await.unwrap();
    assert_eq!(stored, 1);
    w.drop().await;
}

#[tokio::test]
async fn r3_writes_need_the_client_write_permission() {
    let w = World::new().await;
    let client = w.client("Fictional Garage", None).await;
    let ann = w.add(&client, person("Ann", None)).await;
    for role in [R::ReadOnly, R::Bookkeeper] {
        let add = AddContact {
            client_id: client.id,
            input: person("Bob", None),
        };
        assert_eq!(code(w.run_in(w.org, role, add).await), "permission_denied");
        let attempt = update(&ann, person("Changed", None));
        assert_eq!(
            code(w.run_in(w.org, role, attempt).await),
            "permission_denied"
        );
        let attempt = remove(&ann);
        assert_eq!(
            code(w.run_in(w.org, role, attempt).await),
            "permission_denied"
        );
        let attempt = promote(&ann);
        assert_eq!(
            code(w.run_in(w.org, role, attempt).await),
            "permission_denied"
        );
    }
    let member = w.run_in(w.org, R::Member, update(&ann, person("Ann", None)));
    assert_eq!(member.await.unwrap().version, 2);
    w.drop().await;
}
