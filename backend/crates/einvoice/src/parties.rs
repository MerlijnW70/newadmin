use std::io;

use documents::{BuyerSnapshot, SellerSnapshot, SnapshotAddress};

use crate::writer::Xml;

pub const COC_SCHEME: &str = "0106";
pub const VAT_SCHEME: &str = "9944";
pub const PERSON: &str = "person";

pub type Endpoint<'a> = (&'static str, &'a str);

pub fn participant_for<'a>(coc: Option<&'a str>, vat: Option<&'a str>) -> Option<Endpoint<'a>> {
    match (coc, vat) {
        (Some(coc), _) => Some((COC_SCHEME, coc)),
        (None, Some(vat)) => Some((VAT_SCHEME, vat)),
        (None, None) => None,
    }
}

pub fn buyer_endpoint(buyer: &BuyerSnapshot) -> Option<Endpoint<'_>> {
    participant_for(buyer.coc_number.as_deref(), buyer.vat_number.as_deref())
}

struct Party<'a> {
    endpoint: Option<Endpoint<'a>>,
    name: &'a str,
    address: &'a SnapshotAddress,
    vat: Option<&'a str>,
    coc: Option<&'a str>,
    phone: Option<&'a str>,
    email: Option<&'a str>,
}

fn address(xml: &mut Xml, address: &SnapshotAddress) -> io::Result<()> {
    xml.open("cac:PostalAddress", &[])?;
    xml.optional("cbc:StreetName", address.street.as_deref())?;
    xml.optional("cbc:CityName", address.city.as_deref())?;
    xml.optional("cbc:PostalZone", address.postal_code.as_deref())?;
    xml.open("cac:Country", &[])?;
    xml.text("cbc:IdentificationCode", &address.country_code)?;
    xml.close("cac:Country")?;
    xml.close("cac:PostalAddress")
}

fn party(xml: &mut Xml, wrapper: &str, party: &Party) -> io::Result<()> {
    xml.open(wrapper, &[])?;
    xml.open("cac:Party", &[])?;
    if let Some((scheme, id)) = party.endpoint {
        xml.leaf("cbc:EndpointID", &[("schemeID", scheme)], id)?;
    }
    xml.open("cac:PartyName", &[])?;
    xml.text("cbc:Name", party.name)?;
    xml.close("cac:PartyName")?;
    address(xml, party.address)?;
    if let Some(vat) = party.vat {
        xml.open("cac:PartyTaxScheme", &[])?;
        xml.text("cbc:CompanyID", vat)?;
        xml.open("cac:TaxScheme", &[])?;
        xml.text("cbc:ID", "VAT")?;
        xml.close("cac:TaxScheme")?;
        xml.close("cac:PartyTaxScheme")?;
    }
    xml.open("cac:PartyLegalEntity", &[])?;
    xml.text("cbc:RegistrationName", party.name)?;
    if let Some(coc) = party.coc {
        xml.leaf("cbc:CompanyID", &[("schemeID", COC_SCHEME)], coc)?;
    }
    xml.close("cac:PartyLegalEntity")?;
    if party.phone.is_some() || party.email.is_some() {
        xml.open("cac:Contact", &[])?;
        xml.optional("cbc:Telephone", party.phone)?;
        xml.optional("cbc:ElectronicMail", party.email)?;
        xml.close("cac:Contact")?;
    }
    xml.close("cac:Party")?;
    xml.close(wrapper)
}

pub fn seller_party(xml: &mut Xml, seller: &SellerSnapshot, at: Endpoint) -> io::Result<()> {
    let seller_party = Party {
        endpoint: Some(at),
        name: &seller.legal_name,
        address: &seller.address,
        vat: seller.vat_number.as_deref(),
        coc: seller.coc_number.as_deref(),
        phone: seller.phone.as_deref(),
        email: seller.email.as_deref(),
    };
    party(xml, "cac:AccountingSupplierParty", &seller_party)
}

pub fn buyer_party(xml: &mut Xml, buyer: &BuyerSnapshot) -> io::Result<()> {
    let vat = buyer.vat_number.as_deref().filter(|_| buyer.kind != PERSON);
    let buyer_party = Party {
        endpoint: buyer_endpoint(buyer),
        name: &buyer.name,
        address: &buyer.address,
        vat,
        coc: buyer.coc_number.as_deref(),
        phone: None,
        email: buyer.email.as_deref(),
    };
    party(xml, "cac:AccountingCustomerParty", &buyer_party)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_prefer_the_coc_number_then_the_vat_number() {
        assert_eq!(participant_for(Some("1"), Some("2")), Some(("0106", "1")));
        assert_eq!(participant_for(Some("1"), None), Some(("0106", "1")));
        assert_eq!(participant_for(None, Some("2")), Some(("9944", "2")));
        assert_eq!(participant_for(None, None), None);
        assert_eq!((COC_SCHEME, VAT_SCHEME, PERSON), ("0106", "9944", "person"));
    }
}
