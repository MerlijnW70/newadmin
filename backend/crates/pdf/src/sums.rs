use documents::{Document, DocumentKind, SellerSnapshot};
use kernel::format::{date, decimal, money, money_value, percent};
use kernel::{AppResult, Locale};
use rust_decimal::Decimal;

use crate::build::{row, vat_label};
use crate::format::{iban, inconsistent};
use crate::labels::Text;
use crate::model::{Acceptance, MetaRow, Terms, TotalKind, TotalRow};

fn total(label: Text, amount: String, kind: TotalKind, locale: Locale) -> TotalRow {
    TotalRow {
        label: label.text(locale).to_string(),
        amount,
        kind,
    }
}

fn computed(document: &Document, locale: Locale) -> AppResult<Vec<TotalRow>> {
    let totals = &document.totals;
    let mut rows = vec![total(
        Text::Subtotal,
        money(&totals.lines_net, locale)?,
        TotalKind::Plain,
        locale,
    )];
    if let Some(basis_points) = document.discount_basis_points.filter(|points| *points > 0) {
        let shown = percent(basis_points, locale);
        let allowance = -decimal(&totals.allowance_total)?;
        rows.push(TotalRow {
            label: Text::Discount.fill(locale, &[("percent", &shown)]),
            amount: money_value(allowance, locale),
            kind: TotalKind::Plain,
        });
    }
    for group in &totals.breakdown {
        let rate = vat_label(&group.category, group.basis_points, locale);
        let basis = money(&group.taxable, locale)?;
        let values = [("percent", rate.as_str()), ("basis", basis.as_str())];
        rows.push(TotalRow {
            label: Text::VatRow.fill(locale, &values),
            amount: money(&group.tax, locale)?,
            kind: TotalKind::Plain,
        });
    }
    rows.push(total(
        Text::Total,
        money(&totals.payable, locale)?,
        TotalKind::Total,
        locale,
    ));
    Ok(rows)
}

fn settled(document: &Document, locale: Locale) -> AppResult<Vec<TotalRow>> {
    let open = document.open_total.as_deref();
    let Some(open) = open.filter(|_| document.kind == DocumentKind::Invoice) else {
        return Ok(Vec::new());
    };
    let open = decimal(open)?;
    let payable = decimal(&document.totals.payable)?;
    if open == payable {
        return Ok(Vec::new());
    }
    let credited = match document.credited_total.as_deref() {
        Some(credited) => decimal(credited)?.abs(),
        None => Decimal::ZERO,
    };
    let paid = payable
        .checked_sub(credited)
        .and_then(|rest| rest.checked_sub(open))
        .ok_or_else(|| inconsistent("paid"))?;
    let mut rows = Vec::new();
    let parts = [(Text::Credited, credited), (Text::Paid, paid)];
    for (label, amount) in parts {
        if amount > Decimal::ZERO {
            rows.push(total(
                label,
                money_value(-amount, locale),
                TotalKind::Plain,
                locale,
            ));
        }
    }
    rows.push(total(
        Text::Due,
        money_value(open, locale),
        TotalKind::Due,
        locale,
    ));
    Ok(rows)
}

pub fn totals(document: &Document, locale: Locale) -> AppResult<Vec<TotalRow>> {
    let mut rows = match &document.source_totals {
        Some(source) => vec![
            total(
                Text::TaxExclusive,
                money(&source.tax_exclusive, locale)?,
                TotalKind::Plain,
                locale,
            ),
            total(
                Text::VatTotal,
                money(&source.vat_total, locale)?,
                TotalKind::Plain,
                locale,
            ),
            total(
                Text::Total,
                money(&source.payable, locale)?,
                TotalKind::Total,
                locale,
            ),
        ],
        None => computed(document, locale)?,
    };
    let optional = document.lines.iter().any(|line| line.optional);
    if document.kind == DocumentKind::Quote && optional {
        rows.push(total(
            Text::OptionalTotal,
            money(&document.optional_lines_net, locale)?,
            TotalKind::Note,
            locale,
        ));
    }
    rows.extend(settled(document, locale)?);
    Ok(rows)
}

fn due_amount(document: &Document) -> &str {
    let source = document.source_totals.as_ref();
    let stated = source.map_or(document.totals.payable.as_str(), |source| {
        source.payable.as_str()
    });
    document.open_total.as_deref().unwrap_or(stated)
}

fn payment_rows(
    document: &Document,
    number: Option<&str>,
    seller: &SellerSnapshot,
    locale: Locale,
) -> AppResult<Vec<MetaRow>> {
    let mut rows = vec![row(
        Text::PaymentAmount,
        money(due_amount(document), locale)?,
        locale,
    )];
    if let Some(due) = &document.due_date {
        rows.push(row(Text::PaymentDueBy, date(due, locale)?, locale));
    }
    if let Some(account) = &seller.iban {
        rows.push(row(Text::PaymentIban, iban(account), locale));
        let name = seller.legal_name.clone();
        rows.push(row(Text::PaymentAccount, name, locale));
    }
    if let Some(number) = number {
        rows.push(row(Text::PaymentReference, number.to_string(), locale));
    }
    Ok(rows)
}

pub fn terms(
    document: &Document,
    number: Option<&str>,
    seller: &SellerSnapshot,
    locale: Locale,
) -> AppResult<Terms> {
    let payment = Text::PaymentHeading.text(locale).to_string();
    Ok(match document.kind {
        DocumentKind::Invoice => Terms {
            heading: payment,
            rows: payment_rows(document, number, seller, locale)?,
            text: None,
        },
        DocumentKind::CreditNote => Terms {
            heading: payment,
            rows: Vec::new(),
            text: Some(Text::PaymentCreditNote.text(locale).to_string()),
        },
        DocumentKind::Quote => Terms {
            heading: Text::TermsHeading.text(locale).to_string(),
            rows: Vec::new(),
            text: match &document.valid_until {
                Some(until) => {
                    let shown = date(until, locale)?;
                    Some(Text::TermsValid.fill(locale, &[("date", &shown)]))
                }
                None => None,
            },
        },
    })
}

pub fn acceptance(kind: DocumentKind, locale: Locale) -> Option<Acceptance> {
    let text = |text: Text| text.text(locale).to_string();
    (kind == DocumentKind::Quote).then(|| Acceptance {
        heading: text(Text::AcceptHeading),
        text: text(Text::AcceptText),
        name: text(Text::AcceptName),
        signature: text(Text::AcceptSignature),
    })
}
