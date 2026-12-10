pub mod extras;
pub mod header;
pub mod lines;
pub mod model;
pub mod query;
pub mod tiers;
pub mod unit;
pub mod validate;
pub mod view;

pub use extras::{LineKind, validate_line_for};
pub use header::{CreateDocument, UpdateHeader};
pub use lines::{AddLine, MoveLine, RemoveLine, UpdateLine};
pub use model::{
    Document, DocumentLine, DocumentPage, DocumentSummary, DocumentTotals, HeaderInput, LineInput,
    LineTier, LineVat, TierInput, VatBreakdown,
};
pub use query::{DocumentQuery, get_document, list_documents};
pub use tiers::{Tier, effective_unit_price, next_tier};
pub use unit::Unit;
pub use validate::{validate_header, validate_line};
