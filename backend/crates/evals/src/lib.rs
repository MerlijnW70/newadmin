pub mod case;
pub mod compare;
pub mod replay;
pub mod report;
pub mod run;
pub mod world;

use std::path::PathBuf;

pub use case::{Case, Expected, ExpectedStep, Kind, load_cases};
pub use compare::{Actual, ActualStep, Verdict, differences};
pub use replay::{REPLAY_MODEL, ReplayProvider};
pub use report::{CaseReport, KindSummary, Report};
pub use run::{Plan, Source, run_case, run_cases};

pub fn cases_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("cases")
}
