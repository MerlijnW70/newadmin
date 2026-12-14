#![cfg(test)]

use std::path::Path;

const DOCUMENT_CRATES: [&str; 9] = [
    "db",
    "commands",
    "documents",
    "invoicing",
    "pdf",
    "einvoice",
    "org",
    "outbox",
    "mail",
];

fn dependencies(manifest: &str) -> Vec<String> {
    let parsed: toml::Table = toml::from_str(manifest).unwrap();
    ["dependencies", "dev-dependencies", "build-dependencies"]
        .iter()
        .filter_map(|section| parsed.get(*section).and_then(toml::Value::as_table))
        .flat_map(|table| table.keys().cloned())
        .collect()
}

fn manifest(krate: &str) -> String {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    std::fs::read_to_string(crates.join(krate).join("Cargo.toml")).unwrap()
}

fn banned<'a>(manifest: &str, crates: &[&'a str]) -> Vec<&'a str> {
    let present = dependencies(manifest);
    crates
        .iter()
        .copied()
        .filter(|krate| present.iter().any(|name| name == krate))
        .collect()
}

#[test]
fn r3_the_checker_sees_every_dependency_section() {
    let manifest = "[dependencies]\nmail.workspace = true\n\n[dev-dependencies]\npdf = \"1\"\n\n[build-dependencies]\norg = \"1\"\n";
    assert_eq!(banned(manifest, &DOCUMENT_CRATES), ["pdf", "org", "mail"]);
    assert!(banned("[dependencies]\nmail_transport = \"1\"\n", &["mail"]).is_empty());
}

#[test]
fn e1_auth_depends_on_the_transport_and_never_on_document_mail() {
    let auth = manifest("auth");
    assert!(dependencies(&auth).contains(&"mail_transport".to_string()));
    let forbidden = ["mail", "invoicing", "documents", "pdf", "einvoice"];
    assert_eq!(banned(&auth, &forbidden), Vec::<&str>::new());
}

#[test]
fn r3_the_transport_depends_on_no_document_crate() {
    let transport = manifest("mail_transport");
    assert_eq!(banned(&transport, &DOCUMENT_CRATES), Vec::<&str>::new());
}
