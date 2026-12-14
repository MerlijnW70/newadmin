use std::collections::HashSet;

use importer::{Action, ActionCounts, DocumentPlan, ImportBatch, ImportError, ImportReport};
use kernel::AppResult;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::client::RompslompClient;
use crate::map::{Source, kind_of, map_batch};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AdapterSummary {
    pub contacts: usize,
    pub invoices: usize,
    pub credit_notes: usize,
    pub quotes: usize,
    pub skipped_drafts: usize,
    pub skipped_suppliers: usize,
}

pub const VAT_TYPES: &str = "vat_types";
pub const CONTACTS: &str = "contacts";
pub const SALES_INVOICES: &str = "sales_invoices";
pub const QUOTATIONS: &str = "quotations";

pub async fn fetch_batch(
    client: &RompslompClient,
) -> AppResult<(ImportBatch, AdapterSummary, Vec<ImportError>)> {
    let vat_types = client.get_all(VAT_TYPES, &[]).await?;
    let contacts = client
        .get_all(CONTACTS, &[("selection", "customers")])
        .await?;
    let credit_ids = client
        .get_all(SALES_INVOICES, &[("selection", "credit_invoices")])
        .await?;
    let invoices = client.get_all(SALES_INVOICES, &[]).await?;
    let quotes = client.get_all(QUOTATIONS, &[]).await?;
    let source = Source {
        vat_types,
        contacts,
        credit_ids,
        invoices,
        quotes,
    };
    Ok(map_batch(&source))
}

pub fn merge_errors(report: &mut ImportReport, errors: Vec<ImportError>) {
    let mut seen = HashSet::new();
    for error in &errors {
        let Some(kind) = kind_of(&error.external_id) else {
            continue;
        };
        if seen.insert(error.external_id.clone()) {
            report.documents.push(DocumentPlan {
                external_id: error.external_id.clone(),
                kind,
                number: String::new(),
                action: Action::Error,
                target_id: None,
            });
        }
    }
    report.errors.extend(errors);
    report.counts.documents = ActionCounts::of(report.documents.iter().map(|plan| plan.action));
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use documents::DocumentKind;
    use importer::{ImportCounts, ImportSource, RecordKind};

    use super::*;
    use kernel::Code;

    const X: Code = Code::new("x");
    use crate::map::{DRAFT_STATUS, EURO, MAX_LINE_DESCRIPTION_CHARS, external_id, map_quote};
    use crate::model::{InvoiceLine, Quotation};

    fn plan(id: &str, action: Action) -> DocumentPlan {
        DocumentPlan {
            external_id: id.into(),
            kind: DocumentKind::Invoice,
            number: "1".into(),
            action,
            target_id: None,
        }
    }

    #[test]
    fn adapter_errors_become_error_plans_and_counts() {
        let mut report = ImportReport {
            source: ImportSource::Rompslomp,
            clients: vec![],
            documents: vec![plan("invoice-1", Action::Create)],
            errors: vec![],
            warnings: vec![],
            counters: vec![],
            counts: ImportCounts::default(),
        };
        let error = |id: &str, field: &str| ImportError::new(RecordKind::Document, id, field, X);
        let errors = vec![
            error("credit_note-2", "currency"),
            error("credit_note-2", "line.vat"),
            error("quote-3", "line.vat"),
            error("bad", "currency"),
        ];
        merge_errors(&mut report, errors.clone());
        let plans: Vec<(&str, DocumentKind, &str, Action)> = report
            .documents
            .iter()
            .map(|p| (p.external_id.as_str(), p.kind, p.number.as_str(), p.action))
            .collect();
        let expected = vec![
            ("invoice-1", DocumentKind::Invoice, "1", Action::Create),
            ("credit_note-2", DocumentKind::CreditNote, "", Action::Error),
            ("quote-3", DocumentKind::Quote, "", Action::Error),
        ];
        assert_eq!(plans, expected);
        assert!(report.documents.iter().all(|p| p.target_id.is_none()));
        assert_eq!(report.errors, errors);
        let counts = ActionCounts {
            create: 1,
            error: 2,
            ..ActionCounts::default()
        };
        assert_eq!(report.counts.documents, counts);
        assert!(report.counts.has_errors());
        assert_eq!(report.counts.clients, ActionCounts::default());
    }

    fn s(text: &str) -> Option<String> {
        Some(text.into())
    }

    fn line(vat_type_id: Option<i64>, vat_rate: &str) -> InvoiceLine {
        InvoiceLine {
            vat_rate: s(vat_rate),
            vat_type_id,
            ..InvoiceLine::default()
        }
    }

    #[test]
    fn quotes_follow_the_invoice_mapping() {
        let quote = Quotation {
            id: 3,
            invoice_number: s("2026-O001"),
            date: s("2026-01-10"),
            contact_id: Some(7),
            status: s("approved"),
            invoice_lines: vec![line(None, "0.09")],
        };
        let document = map_quote(&quote, &HashMap::new()).unwrap();
        assert_eq!(
            (document.kind, document.external_id.as_str()),
            (DocumentKind::Quote, "quote-3")
        );
        assert_eq!(
            (document.number.as_str(), document.issue_date.as_str()),
            ("2026-O001", "2026-01-10")
        );
        assert_eq!(document.client_external_id, "7");
        assert_eq!(document.source_status, s("approved"));
        assert_eq!((document.valid_until, document.source_totals), (None, None));
        assert_eq!(document.lines[0].vat.basis_points, 900);
        let empty = Quotation {
            id: 4,
            ..Quotation::default()
        };
        let document = map_quote(&empty, &HashMap::new()).unwrap();
        assert_eq!(
            (document.number, document.issue_date),
            (String::new(), String::new())
        );
    }

    #[test]
    fn external_ids_carry_their_kind() {
        assert_eq!(external_id(DocumentKind::CreditNote, 12), "credit_note-12");
        assert_eq!(kind_of("credit_note-12"), Some(DocumentKind::CreditNote));
        assert_eq!(kind_of("quote-1"), Some(DocumentKind::Quote));
        assert_eq!(kind_of("invoice-1"), Some(DocumentKind::Invoice));
        assert_eq!(kind_of("other-1"), None);
        assert_eq!(kind_of("invoice"), None);
        assert_eq!(
            (DRAFT_STATUS, EURO, MAX_LINE_DESCRIPTION_CHARS),
            ("concept", "eur", 2000)
        );
    }
}
