use crate::model::{MatchRule, OpenItem, Suggestion, TxFacts, plain};

pub const MAX_SUGGESTIONS: usize = 5;
pub const LEGAL_FORMS: [&str; 7] = ["bv", "b.v.", "vof", "v.o.f.", "nv", "n.v.", "holding"];

pub fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(String::from)
        .collect()
}

pub fn mentions(haystack: &[String], number: &str) -> bool {
    let wanted: String = tokens(number).concat();
    if wanted.is_empty() {
        return false;
    }
    (0..haystack.len())
        .filter_map(|start| haystack.get(start..))
        .any(|tail| {
            let mut joined = String::new();
            tail.iter().any(|token| {
                joined.push_str(token);
                joined == wanted
            })
        })
}

pub fn normalize_name(name: &str) -> String {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split_whitespace()
        .filter(|word| !LEGAL_FORMS.contains(word))
        .collect();
    words.join(" ")
}

pub fn name_matches(counterparty: Option<&str>, client: &str) -> bool {
    let client = normalize_name(client);
    let counterparty = counterparty.map(normalize_name).unwrap_or_default();
    !client.is_empty() && counterparty.contains(&client)
}

fn same_sign(amount: i64, outstanding: i64) -> bool {
    amount.signum() == outstanding.signum()
}

fn mentioned<'a>(haystack: &[String], item: &'a OpenItem) -> Option<Option<&'a String>> {
    if mentions(haystack, &item.number) {
        return Some(None);
    }
    let credit = item.credit_numbers.iter().find(|n| mentions(haystack, n));
    credit.map(Some)
}

fn rule(
    tx: &TxFacts<'_>,
    haystack: &[String],
    item: &OpenItem,
    unique: bool,
) -> Option<(MatchRule, Option<String>)> {
    let amount = tx.amount;
    let equal = amount == item.outstanding;
    if let Some(credit) = mentioned(haystack, item) {
        let credit = credit.cloned();
        if equal {
            return Some((MatchRule::Exact, credit));
        }
        let within = amount.abs() <= item.outstanding.abs();
        let rule = same_sign(amount, item.outstanding) && within;
        return rule.then_some((MatchRule::Reference, credit));
    }
    if equal && name_matches(tx.counterparty_name, &item.client_name) {
        return Some((MatchRule::AmountAndName, None));
    }
    (equal && unique).then_some((MatchRule::AmountOnly, None))
}

pub fn suggest(tx: &TxFacts<'_>, open: &[OpenItem]) -> Vec<Suggestion> {
    let text = [tx.remittance, tx.structured_ref].map(Option::unwrap_or_default);
    let haystack = tokens(&text.join(" "));
    let open: Vec<&OpenItem> = open.iter().filter(|item| item.outstanding != 0).collect();
    let equal = open.iter().filter(|item| item.outstanding == tx.amount);
    let unique = equal.count() == 1;
    let mut found: Vec<Suggestion> = open
        .into_iter()
        .filter_map(|item| {
            let (rule, credit_note_number) = rule(tx, &haystack, item, unique)?;
            Some(Suggestion {
                document_id: item.document_id,
                number: item.number.clone(),
                client_name: item.client_name.clone(),
                outstanding: plain(item.outstanding),
                rule,
                credit_note_number,
            })
        })
        .collect();
    found.sort_by(|a, b| {
        let key = |s: &Suggestion| (s.rule, s.number.clone(), s.document_id);
        key(a).cmp(&key(b))
    });
    found.truncate(MAX_SUGGESTIONS);
    found
}

pub fn auto_matchable(suggestions: &[Suggestion]) -> bool {
    let exact = suggestions.iter().filter(|s| s.rule == MatchRule::Exact);
    exact.count() == 1
}
