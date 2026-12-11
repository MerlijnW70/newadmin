use kernel::Locale;
use serde_json::Value;

pub const LOCALE_MARKER: &str = "locale: ";
pub const DOCUMENT_HEADING: &str = "## Document in context";
pub const RECONCILE_PARAGRAPH: &str = "To reconcile an unmatched bank transaction, first read \
     bank.list_transactions and receivables.list. Then propose one payments.record step per \
     allocation, with the booking date as paid_on, method bank_transfer, and the bank reference \
     as the payment reference. Follow with one bank.match_transaction step whose payment_ids \
     are step references such as {\"$step\": 0, \"$pointer\": \"/id\"}. Propose \
     bank.ignore_transaction only with a concrete reason. Never guess when the amounts do not \
     add up; say so in the reply instead.";

#[derive(Debug, Clone, PartialEq)]
pub struct PromptContext {
    pub organization: String,
    pub date: String,
    pub locale: Locale,
    pub document: Option<Value>,
}

pub fn locale_name(locale: Locale) -> &'static str {
    match locale {
        Locale::Nl => "Dutch",
        Locale::En => "English",
    }
}

pub fn locale_of(system: &str) -> Option<Locale> {
    system
        .lines()
        .find_map(|line| match line.trim().strip_prefix(LOCALE_MARKER) {
            Some("nl") => Some(Locale::Nl),
            Some("en") => Some(Locale::En),
            _ => None,
        })
}

pub fn system_prompt(ctx: &PromptContext) -> String {
    let organization = &ctx.organization;
    let date = &ctx.date;
    let language = locale_name(ctx.locale);
    let marker = ctx.locale.as_str();
    let mut text = format!(
        "You help run the books of the organization {organization}.\n\
         Today's date is {date}.\n\
         Reply in {language}.\n\
         {LOCALE_MARKER}{marker}\n\
         \n\
         Read tools run immediately and return their output.\n\
         Write tools are never executed directly. Each write call is recorded as the next step \
         of one proposal that the user reviews and approves.\n\
         A later step can use an earlier step's output with \
         {{\"$step\": n, \"$pointer\": \"/id\"}} (or \"/version\"). Step numbers start at 0, \
         in the order of the write calls.\n\
         Never claim that a change has been made. End by summarizing the proposal in one or two \
         sentences.\n\
         \n\
         {RECONCILE_PARAGRAPH}\n"
    );
    if let Some(document) = &ctx.document {
        text.push_str(&format!("\n{DOCUMENT_HEADING}\n{document}\n"));
    }
    text
}
