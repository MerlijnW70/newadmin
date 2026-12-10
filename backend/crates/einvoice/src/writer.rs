use std::io;

use documents::{BuyerSnapshot, SellerSnapshot};
use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};

use crate::codes::Category;
use crate::parties::{buyer_party, seller_party};
use crate::totals::{Amounts, amount};

pub const CUSTOMIZATION_ID: &str =
    "urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0";
pub const PROFILE_ID: &str = "urn:fdc:peppol.eu:2017:poacc:billing:01:1.0";
pub const SEPA_CREDIT_TRANSFER: &str = "58";
const CAC: &str = "urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2";
const CBC: &str = "urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2";

pub struct Xml {
    writer: Writer<Vec<u8>>,
}

impl Default for Xml {
    fn default() -> Xml {
        Xml {
            writer: Writer::new_with_indent(Vec::new(), b' ', 2),
        }
    }
}

impl Xml {
    pub fn open(&mut self, name: &str, attributes: &[(&str, &str)]) -> io::Result<()> {
        let start = BytesStart::new(name).with_attributes(attributes.iter().copied());
        self.writer.write_event(Event::Start(start))
    }

    pub fn close(&mut self, name: &str) -> io::Result<()> {
        self.writer.write_event(Event::End(BytesEnd::new(name)))
    }

    pub fn leaf(&mut self, name: &str, attributes: &[(&str, &str)], text: &str) -> io::Result<()> {
        let element = self.writer.create_element(name);
        let element = element.with_attributes(attributes.iter().copied());
        element.write_text_content(BytesText::new(text))?;
        Ok(())
    }

    pub fn text(&mut self, name: &str, text: &str) -> io::Result<()> {
        self.leaf(name, &[], text)
    }

    pub fn optional(&mut self, name: &str, text: Option<&str>) -> io::Result<()> {
        match text {
            Some(text) => self.text(name, text),
            None => Ok(()),
        }
    }

    pub fn amount(&mut self, name: &str, cents: i64, currency: &str) -> io::Result<()> {
        self.leaf(name, &[("currencyID", currency)], &amount(cents))
    }

    pub fn finish(self) -> io::Result<String> {
        let mut bytes = self.writer.into_inner();
        bytes.push(b'\n');
        String::from_utf8(bytes).map_err(io::Error::other)
    }
}

pub struct Export<'a> {
    pub credit: bool,
    pub number: &'a str,
    pub issue_date: &'a str,
    pub due_date: Option<&'a str>,
    pub notes: Option<&'a str>,
    pub currency: &'a str,
    pub buyer_reference: &'a str,
    pub billing: Option<(&'a str, Option<&'a str>)>,
    pub seller: &'a SellerSnapshot,
    pub seller_endpoint: (&'static str, &'a str),
    pub buyer: &'a BuyerSnapshot,
    pub payment_terms: Option<String>,
    pub amounts: &'a Amounts,
}

impl Export<'_> {
    fn root(&self) -> (&'static str, &'static str) {
        if self.credit {
            (
                "CreditNote",
                "urn:oasis:names:specification:ubl:schema:xsd:CreditNote-2",
            )
        } else {
            (
                "Invoice",
                "urn:oasis:names:specification:ubl:schema:xsd:Invoice-2",
            )
        }
    }
}

pub fn tax_category(
    xml: &mut Xml,
    name: &str,
    category: &Category,
    reason: bool,
) -> io::Result<()> {
    xml.open(name, &[])?;
    xml.text("cbc:ID", &category.code)?;
    xml.optional("cbc:Percent", category.percent().as_deref())?;
    if reason {
        xml.optional("cbc:TaxExemptionReasonCode", category.exemption_reason())?;
    }
    xml.open("cac:TaxScheme", &[])?;
    xml.text("cbc:ID", "VAT")?;
    xml.close("cac:TaxScheme")?;
    xml.close(name)
}

fn header(xml: &mut Xml, export: &Export) -> io::Result<()> {
    xml.text("cbc:CustomizationID", CUSTOMIZATION_ID)?;
    xml.text("cbc:ProfileID", PROFILE_ID)?;
    xml.text("cbc:ID", export.number)?;
    xml.text("cbc:IssueDate", export.issue_date)?;
    if export.credit {
        xml.text("cbc:CreditNoteTypeCode", "381")?;
    } else {
        xml.optional("cbc:DueDate", export.due_date)?;
        xml.text("cbc:InvoiceTypeCode", "380")?;
    }
    xml.optional("cbc:Note", export.notes)?;
    xml.text("cbc:DocumentCurrencyCode", export.currency)?;
    xml.text("cbc:BuyerReference", export.buyer_reference)?;
    if let Some((number, issue_date)) = export.billing {
        xml.open("cac:BillingReference", &[])?;
        xml.open("cac:InvoiceDocumentReference", &[])?;
        xml.text("cbc:ID", number)?;
        xml.optional("cbc:IssueDate", issue_date)?;
        xml.close("cac:InvoiceDocumentReference")?;
        xml.close("cac:BillingReference")?;
    }
    Ok(())
}

pub fn compact(iban: &str) -> String {
    iban.chars().filter(|c| !c.is_whitespace()).collect()
}

fn payment(xml: &mut Xml, export: &Export) -> io::Result<()> {
    if export.credit {
        if let Some(due_date) = export.due_date {
            xml.open("cac:PaymentMeans", &[])?;
            xml.text("cbc:PaymentMeansCode", SEPA_CREDIT_TRANSFER)?;
            xml.text("cbc:PaymentDueDate", due_date)?;
            xml.close("cac:PaymentMeans")?;
        }
        return Ok(());
    }
    xml.open("cac:PaymentMeans", &[])?;
    xml.text("cbc:PaymentMeansCode", SEPA_CREDIT_TRANSFER)?;
    xml.text("cbc:PaymentID", export.number)?;
    xml.open("cac:PayeeFinancialAccount", &[])?;
    let iban = export.seller.iban.as_deref().map(compact);
    xml.optional("cbc:ID", iban.as_deref())?;
    if let Some(bic) = export.seller.bic.as_deref() {
        xml.open("cac:FinancialInstitutionBranch", &[])?;
        xml.text("cbc:ID", bic)?;
        xml.close("cac:FinancialInstitutionBranch")?;
    }
    xml.close("cac:PayeeFinancialAccount")?;
    xml.close("cac:PaymentMeans")?;
    if let Some(terms) = export.payment_terms.as_deref() {
        xml.open("cac:PaymentTerms", &[])?;
        xml.text("cbc:Note", terms)?;
        xml.close("cac:PaymentTerms")?;
    }
    Ok(())
}

fn allowances(xml: &mut Xml, export: &Export) -> io::Result<()> {
    for allowance in &export.amounts.allowances {
        xml.open("cac:AllowanceCharge", &[])?;
        xml.text("cbc:ChargeIndicator", "false")?;
        xml.text("cbc:AllowanceChargeReason", &allowance.reason)?;
        xml.amount("cbc:Amount", allowance.amount, export.currency)?;
        tax_category(xml, "cac:TaxCategory", &allowance.category, false)?;
        xml.close("cac:AllowanceCharge")?;
    }
    Ok(())
}

fn taxes(xml: &mut Xml, export: &Export) -> io::Result<()> {
    let amounts = export.amounts;
    let currency = export.currency;
    xml.open("cac:TaxTotal", &[])?;
    xml.amount("cbc:TaxAmount", amounts.monetary.tax_total, currency)?;
    for subtotal in &amounts.subtotals {
        xml.open("cac:TaxSubtotal", &[])?;
        xml.amount("cbc:TaxableAmount", subtotal.taxable, currency)?;
        xml.amount("cbc:TaxAmount", subtotal.tax, currency)?;
        tax_category(xml, "cac:TaxCategory", &subtotal.category, true)?;
        xml.close("cac:TaxSubtotal")?;
    }
    xml.close("cac:TaxTotal")?;
    let monetary = &amounts.monetary;
    xml.open("cac:LegalMonetaryTotal", &[])?;
    xml.amount("cbc:LineExtensionAmount", monetary.line_extension, currency)?;
    xml.amount("cbc:TaxExclusiveAmount", monetary.tax_exclusive, currency)?;
    xml.amount("cbc:TaxInclusiveAmount", monetary.tax_inclusive, currency)?;
    if monetary.allowance_total != 0 {
        xml.amount(
            "cbc:AllowanceTotalAmount",
            monetary.allowance_total,
            currency,
        )?;
    }
    xml.amount("cbc:PayableAmount", monetary.payable, currency)?;
    xml.close("cac:LegalMonetaryTotal")
}

fn lines(xml: &mut Xml, export: &Export) -> io::Result<()> {
    let (element, quantity) = if export.credit {
        ("cac:CreditNoteLine", "cbc:CreditedQuantity")
    } else {
        ("cac:InvoiceLine", "cbc:InvoicedQuantity")
    };
    for line in &export.amounts.lines {
        xml.open(element, &[])?;
        xml.text("cbc:ID", &line.position.to_string())?;
        xml.leaf(quantity, &[("unitCode", line.unit_code)], &line.quantity)?;
        xml.amount("cbc:LineExtensionAmount", line.net, export.currency)?;
        xml.open("cac:Item", &[])?;
        xml.optional("cbc:Description", line.description.as_deref())?;
        xml.text("cbc:Name", &line.name)?;
        tax_category(xml, "cac:ClassifiedTaxCategory", &line.category, false)?;
        xml.close("cac:Item")?;
        xml.open("cac:Price", &[])?;
        let currency = [("currencyID", export.currency)];
        xml.leaf("cbc:PriceAmount", &currency, &line.price)?;
        xml.close("cac:Price")?;
        xml.close(element)?;
    }
    Ok(())
}

pub fn write(export: &Export) -> io::Result<String> {
    let mut xml = Xml::default();
    let declaration = BytesDecl::new("1.0", Some("UTF-8"), None);
    xml.writer.write_event(Event::Decl(declaration))?;
    let (root, namespace) = export.root();
    let namespaces = [("xmlns", namespace), ("xmlns:cac", CAC), ("xmlns:cbc", CBC)];
    xml.open(root, &namespaces)?;
    header(&mut xml, export)?;
    seller_party(&mut xml, export.seller, export.seller_endpoint)?;
    buyer_party(&mut xml, export.buyer)?;
    payment(&mut xml, export)?;
    allowances(&mut xml, export)?;
    taxes(&mut xml, export)?;
    lines(&mut xml, export)?;
    xml.close(root)?;
    xml.finish()
}

pub fn day_number(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    let valid = parts.next().is_none() && (1..=12).contains(&month) && (1..=31).contains(&day);
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let of_year = (153 * shifted + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    valid.then_some(era * 146_097 + of_era_days - 719_468)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_count_days_since_the_epoch() {
        let cases = [
            ("1970-01-01", 0),
            ("1970-03-01", 59),
            ("2000-02-29", 11_016),
            ("2000-03-01", 11_017),
            ("2026-03-02", 20_514),
            ("2026-04-01", 20_544),
            ("2024-12-31", 20_088),
            ("1969-12-31", -1),
        ];
        for (date, days) in cases {
            assert_eq!(day_number(date), Some(days), "{date}");
        }
        for bad in [
            "2026-13-01",
            "2026-00-01",
            "2026-01-00",
            "2026-01-32",
            "2026-01",
            "x",
        ] {
            assert_eq!(day_number(bad), None, "{bad}");
        }
        assert_eq!(day_number("2026-01-01-01"), None);
        assert_eq!(day_number("2026-01-31"), Some(20_484));
        assert_eq!(day_number("2026-12-01"), Some(20_788));
    }

    #[test]
    fn ibans_are_written_without_spaces() {
        assert_eq!(compact(" AB 12\tCD "), "AB12CD");
        assert_eq!(compact("AB12"), "AB12");
    }

    #[test]
    fn identifiers_are_fixed() {
        let customization =
            "urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0";
        assert_eq!(CUSTOMIZATION_ID, customization);
        assert_eq!(PROFILE_ID, "urn:fdc:peppol.eu:2017:poacc:billing:01:1.0");
        assert_eq!(SEPA_CREDIT_TRANSFER, "58");
    }

    #[test]
    fn text_and_attributes_are_escaped() {
        let mut xml = Xml::default();
        xml.leaf("cbc:Name", &[("a", "x\"<&")], "Fish & <chips> \"x\"")
            .unwrap();
        let text = xml.finish().unwrap();
        let expected =
            "<cbc:Name a=\"x&quot;&lt;&amp;\">Fish &amp; &lt;chips&gt; &quot;x&quot;</cbc:Name>\n";
        assert_eq!(text, expected);
    }
}
