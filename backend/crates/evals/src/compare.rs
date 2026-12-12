use proposals::Proposal;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::case::{Expected, ExpectedStep};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActualStep {
    pub tool: String,
    pub input: Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Actual {
    pub steps: Vec<ActualStep>,
    pub rationales: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Fail,
}

impl Actual {
    pub fn from_proposals(proposals: &[Proposal]) -> Actual {
        Actual {
            steps: proposals
                .iter()
                .flat_map(|proposal| &proposal.steps)
                .map(|step| ActualStep {
                    tool: step.tool.clone(),
                    input: step.input.clone(),
                })
                .collect(),
            rationales: proposals
                .iter()
                .filter_map(|proposal| proposal.rationale.clone())
                .collect(),
        }
    }
}

fn step_differences(position: usize, expected: &ExpectedStep, actual: &ActualStep) -> Vec<String> {
    if expected.tool != actual.tool {
        return vec![format!(
            "step {position}: expected tool {}, got {}",
            expected.tool, actual.tool
        )];
    }
    expected
        .input_subset
        .iter()
        .filter_map(|(field, wanted)| {
            let got = actual.input.get(field);
            match got {
                Some(got) if got == wanted => None,
                Some(got) => Some(format!(
                    "step {position} ({}): field {field}: expected {wanted}, got {got}",
                    actual.tool
                )),
                None => Some(format!(
                    "step {position} ({}): field {field}: expected {wanted}, got nothing",
                    actual.tool
                )),
            }
        })
        .collect()
}

fn tools(steps: impl Iterator<Item = String>) -> String {
    let names: Vec<String> = steps.collect();
    if names.is_empty() {
        "no proposal".into()
    } else {
        names.join(", ")
    }
}

pub fn differences(expected: &Expected, rationale: Option<&str>, actual: &Actual) -> Vec<String> {
    let mut found = Vec::new();
    match expected {
        Expected::Nothing(_) => {
            if !actual.steps.is_empty() {
                let got = tools(actual.steps.iter().map(|step| step.tool.clone()));
                found.push(format!("expected no proposal, got steps: {got}"));
            }
        }
        Expected::Steps(steps) => {
            if steps.len() != actual.steps.len() {
                found.push(format!(
                    "expected {} steps ({}), got {} ({})",
                    steps.len(),
                    tools(steps.iter().map(|step| step.tool.clone())),
                    actual.steps.len(),
                    tools(actual.steps.iter().map(|step| step.tool.clone())),
                ));
            }
            for (position, (wanted, got)) in steps.iter().zip(&actual.steps).enumerate() {
                found.extend(step_differences(position, wanted, got));
            }
        }
    }
    if let Some(wanted) = rationale
        && !actual.rationales.iter().any(|text| text.contains(wanted))
    {
        found.push(format!(
            "expected a rationale containing {wanted:?}, got {:?}",
            actual.rationales
        ));
    }
    found
}

pub fn verdict(differences: &[String]) -> Verdict {
    if differences.is_empty() {
        Verdict::Pass
    } else {
        Verdict::Fail
    }
}
