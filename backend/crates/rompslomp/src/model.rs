use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Contact {
    pub id: i64,
    pub is_individual: Option<bool>,
    pub is_supplier: Option<bool>,
    pub company_name: Option<String>,
    pub contact_person_name: Option<String>,
    pub contact_person_email_address: Option<String>,
    pub address: Option<String>,
    pub zipcode: Option<String>,
    pub city: Option<String>,
    pub country_code: Option<String>,
    pub phone: Option<String>,
    pub vat_number: Option<String>,
    pub kvk_number: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct InvoiceLine {
    pub description: Option<String>,
    pub extended_description: Option<String>,
    pub price_per_unit: Option<String>,
    pub quantity: Option<String>,
    pub vat_rate: Option<String>,
    pub vat_type_id: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SalesInvoice {
    pub id: i64,
    pub invoice_number: Option<String>,
    pub date: Option<String>,
    pub due_date: Option<String>,
    pub status: Option<String>,
    pub payment_status: Option<String>,
    pub currency: Option<String>,
    pub contact_id: Option<i64>,
    pub description: Option<String>,
    pub price_without_vat: Option<String>,
    pub vat_amount: Option<String>,
    pub price_with_vat: Option<String>,
    #[serde(default)]
    pub invoice_lines: Vec<InvoiceLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Quotation {
    pub id: i64,
    pub invoice_number: Option<String>,
    pub date: Option<String>,
    pub contact_id: Option<i64>,
    pub status: Option<String>,
    #[serde(default)]
    pub invoice_lines: Vec<InvoiceLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct VatType {
    pub id: i64,
    pub name: Option<String>,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct SourceId {
    pub id: i64,
}
