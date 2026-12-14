pub mod allocate;
pub mod series;
pub mod template;

pub use allocate::{allocate, lock_series, series_key};
pub use series::{
    Numbering, SERIES_KINDS, Series, SeriesView, SetNext, UpdateSeries, default_template,
    get_numbering, load_series, parse_kind, partner,
};
pub use template::{Period, Reset, Template, period_key, render};
