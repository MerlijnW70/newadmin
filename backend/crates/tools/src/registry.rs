use std::future::Future;
use std::sync::LazyLock;

use bank::{IgnoreTransaction, LinkBankTransaction};
use clients::{
    AddContact, ArchiveClient, CreateClient, MakePrimaryContact, RemoveContact, RestoreClient,
    UpdateClient, UpdateContact,
};
use commands::Batch;
use documents::{AddLine, CreateDocument, MoveLine, RemoveLine, UpdateHeader, UpdateLine};
use inbox::RecordInboxFields;
use invoicing::{AcceptQuote, ConvertQuote, CreditInvoice, DeclineQuote, IssueInvoice, SendQuote};
use kernel::{AppResult, MembershipRole, Permission, role_allows};
use mail::SendDocumentMail;
use payments::{RecordPayment, VoidPayment};
use peppol::SendViaPeppol;
use reminders::DismissReminder;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use crate::bank_read::BankListTransactions;
use crate::contact_tools::ContactsList;
use crate::dispatch::{Call, Write, unknown_tool};
use crate::inbox_tools::{InboxGet, InboxList};
use crate::mail_tools::MailMessages;
use crate::peppol_tools::PeppolTransmissions;
use crate::price_tools::PriceHistory;
use crate::read::{
    ClientsGet, ClientsList, DocumentsGet, DocumentsList, PaymentsList, Read, ReceivablesList,
};
use crate::reminder_tools::{RemindersList, RemindersSend};
use crate::schema::input_schema;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Read,
    Write,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub permission: Permission,
    pub effect: Effect,
    pub auto_allowed: bool,
    pub third_party_text: bool,
    pub input_schema: Value,
}

pub const THIRD_PARTY_TEXT: [&str; 4] = [
    "payments.list",
    "bank.list_transactions",
    "inbox.list",
    "inbox.get",
];

pub trait Tool {
    const NAME: &'static str;
    const PERMISSION: Permission;
    const EFFECT: Effect;
    type Input: ToSchema;

    fn call(call: Call<'_>, input: Value) -> impl Future<Output = AppResult<Value>> + Send;

    fn call_in(
        batch: &mut Batch<'_>,
        input: Value,
    ) -> impl Future<Output = AppResult<Value>> + Send;
}

fn spec<T: Tool>(auto_allowed: bool, description: &'static str) -> ToolSpec {
    ToolSpec {
        name: T::NAME,
        description,
        permission: T::PERMISSION,
        effect: T::EFFECT,
        auto_allowed,
        third_party_text: THIRD_PARTY_TEXT.contains(&T::NAME),
        input_schema: input_schema::<T::Input>(),
    }
}

macro_rules! tools {
    ($($tool:ty => $auto:literal, $description:literal,)*) => {
        fn specs() -> Vec<ToolSpec> {
            vec![$(spec::<$tool>($auto, $description),)*]
        }

        pub(crate) async fn invoke(call: Call<'_>, name: &str, input: Value) -> AppResult<Value> {
            $(
                if name == <$tool as Tool>::NAME {
                    return <$tool as Tool>::call(call, input).await;
                }
            )*
            Err(unknown_tool(name))
        }

        pub(crate) async fn invoke_in(
            batch: &mut Batch<'_>,
            name: &str,
            input: Value,
        ) -> AppResult<Value> {
            $(
                if name == <$tool as Tool>::NAME {
                    return <$tool as Tool>::call_in(batch, input).await;
                }
            )*
            Err(unknown_tool(name))
        }
    };
}

tools! {
    Read<ClientsList> => false, "List the clients of the organization, optionally filtered by a search text, one page at a time.",
    Read<ClientsGet> => false, "Get one client by its id.",
    Write<CreateClient> => true, "Create a client from the given client details.",
    Write<UpdateClient> => true, "Replace the details of a client. The expected version must match the stored version.",
    Write<ArchiveClient> => true, "Archive an active client.",
    Write<RestoreClient> => true, "Restore an archived client.",
    Read<ContactsList> => false, "List the contact persons of one client, primary contact first, with their email address and whether they receive invoices, quotes or reminders.",
    Write<AddContact> => false, "Add a contact person to an active client; the first contact becomes the primary contact. A contact who receives invoices, quotes or reminders needs an email address.",
    Write<UpdateContact> => false, "Replace the details and roles of a contact person. The expected version must match the stored version.",
    Write<RemoveContact> => false, "Remove a contact person from a client; the primary contact can only be removed when it is the last contact.",
    Write<MakePrimaryContact> => false, "Make a contact person the primary contact of its client, in place of the current one.",
    Read<DocumentsList> => false, "List quotes, invoices and credit notes, optionally filtered by kind or client, one page at a time.",
    Read<DocumentsGet> => false, "Get one document with its lines and totals by its id.",
    Write<CreateDocument> => true, "Create a draft quote or invoice for a client, optionally with a subject and an intro for the client.",
    Write<UpdateHeader> => true, "Change the header of a draft document, such as its client, locale, discount, notes, subject or intro.",
    Write<AddLine> => true, "Add a line to a draft document, optionally at a given position.",
    Write<UpdateLine> => true, "Replace one line of a draft document.",
    Write<RemoveLine> => true, "Remove one line from a draft document.",
    Write<MoveLine> => true, "Move one line of a draft document to another position.",
    Write<IssueInvoice> => false, "Issue a draft invoice, which gives it a number and makes it final.",
    Write<CreditInvoice> => false, "Create a draft credit note that reverses an issued invoice.",
    Write<ConvertQuote> => true, "Create a draft invoice from a quote, optionally including chosen optional lines and the client's chosen quantity for lines with tiers.",
    Write<SendQuote> => false, "Send a draft quote, which gives it a number and a validity period.",
    Write<AcceptQuote> => false, "Mark a sent quote as accepted by the client, recording who accepted it and the chosen optional lines and quantities for lines with tiers.",
    Write<DeclineQuote> => false, "Mark a sent quote as declined by the client.",
    Write<RecordPayment> => true, "Record a payment, or with a negative amount a refund, on an issued or imported invoice.",
    Write<VoidPayment> => false, "Void a recorded payment with a reason; payments are never deleted.",
    Read<PaymentsList> => false, "List the payments of one invoice, voided ones included, with its payment status.",
    Read<ReceivablesList> => false, "List issued and imported invoices with their amount due, paid and outstanding, filtered by payment status or client.",
    Read<BankListTransactions> => false, "List bank transactions, filtered by status or statement, each with deterministic match suggestions for open invoices.",
    Write<LinkBankTransaction> => false, "Link an unmatched bank transaction to payments recorded for it; the payments must sum exactly to the transaction amount.",
    Write<IgnoreTransaction> => false, "Mark an unmatched bank transaction as ignored, with a reason, when it pays no invoice.",
    Write<SendViaPeppol> => false, "Queue an issued invoice or credit note for sending to its client over the Peppol network.",
    Read<PeppolTransmissions> => false, "List the Peppol transmissions of one document, newest first, with their status.",
    Read<InboxList> => false, "List the documents received in the inbox, newest first, optionally filtered by status, with their check failures.",
    Read<InboxGet> => false, "Get one received inbox document by its id, with its parsed fields, lines and check failures.",
    Write<RecordInboxFields> => false, "Enter the fields of an inbox document that waits for extraction, such as a PDF or image; the checks run and the document becomes received.",
    Write<SendDocumentMail> => false, "Queue an email to the client of an issued invoice or credit note or a sent or accepted quote, with its PDF and optionally its UBL file attached.",
    Read<MailMessages> => false, "List the emails queued for one document, newest first, with their recipients, attachments and status.",
    Read<RemindersList> => false, "List payment reminders, newest first, optionally filtered by status, with the invoice number, client, level and amount outstanding when prepared.",
    RemindersSend => false, "Send a pending payment reminder to the client by email, with the invoice PDF attached and the amount outstanding today.",
    Write<DismissReminder> => false, "Dismiss a pending payment reminder without sending it; the next level can follow later.",
    Read<PriceHistory> => false, "Look up prices this organization charged before for similar lines, most recent first. Use it before setting any unit price.",
}

static REGISTRY: LazyLock<Vec<ToolSpec>> = LazyLock::new(specs);

pub fn registry() -> &'static [ToolSpec] {
    &REGISTRY
}

pub fn tools_for(role: MembershipRole) -> Vec<&'static ToolSpec> {
    registry()
        .iter()
        .filter(|spec| role_allows(role, spec.permission))
        .collect()
}

pub fn tool(name: &str) -> Option<&'static ToolSpec> {
    registry().iter().find(|spec| spec.name == name)
}
