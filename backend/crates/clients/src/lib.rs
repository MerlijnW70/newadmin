pub mod codes;
pub mod commands;
pub mod contact;
pub mod contact_commands;
pub mod contact_query;
pub mod contact_validate;
pub mod model;
pub mod query;
pub mod recipients;
pub mod validate;

pub use commands::{ArchiveClient, CreateClient, RestoreClient, UpdateClient};
pub use contact::{Contact, ContactInput, ValidContact};
pub use contact_commands::{AddContact, MakePrimaryContact, RemoveContact, UpdateContact};
pub use contact_query::{contacts_of, list_contacts};
pub use contact_validate::validate_contact;
pub use model::{
    Address, AddressInput, Client, ClientInput, ClientPage, ValidAddress, ValidClient,
};
pub use query::{ListQuery, get_client, list_clients};
pub use recipients::{Purpose, recipients};
pub use validate::validate;
