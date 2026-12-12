use std::collections::BTreeMap;

use ai::Usage;
use kernel::{AppError, AppResult};
use serde::{Deserialize, Serialize};

use crate::case::{Case, Kind};
use crate::compare::Verdict;
use crate::run::{Call, usage_of};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseReport {
    pub id: String,
    pub kind: Kind,
    pub result: Verdict,
    pub difference: Vec<String>,
    pub error: Option<String>,
    pub calls: usize,
    pub escalated: bool,
    pub models: Vec<String>,
    pub usage: Usage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KindSummary {
    pub kind: Kind,
    pub cases: usize,
    pub passed: usize,
    pub pass_rate: f64,
    pub escalation_rate: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub model: String,
    pub kinds: Vec<KindSummary>,
    pub models: BTreeMap<String, usize>,
    pub usage: Usage,
    pub cases: Vec<CaseReport>,
}

impl CaseReport {
    pub fn new(
        case: &Case,
        result: Verdict,
        difference: Vec<String>,
        error: Option<String>,
        calls: &[Call],
    ) -> CaseReport {
        CaseReport {
            id: case.id.clone(),
            kind: case.kind,
            result,
            difference,
            error,
            calls: calls.len(),
            escalated: case.kind == Kind::Extraction && calls.len() > 1,
            models: calls
                .iter()
                .map(|call| call.request.model.clone())
                .collect(),
            usage: usage_of(calls),
        }
    }

    pub fn failed(case: &Case, error: String) -> CaseReport {
        CaseReport {
            difference: vec![error.clone()],
            error: Some(error),
            ..CaseReport::new(case, Verdict::Fail, Vec::new(), None, &[])
        }
    }
}

fn rate(part: usize, whole: usize) -> f64 {
    part as f64 / whole as f64
}

fn summary(kind: Kind, cases: &[&CaseReport]) -> KindSummary {
    let passed = cases.iter().filter(|c| c.result == Verdict::Pass).count();
    let escalated = cases.iter().filter(|c| c.escalated).count();
    KindSummary {
        kind,
        cases: cases.len(),
        passed,
        pass_rate: rate(passed, cases.len()),
        escalation_rate: (kind == Kind::Extraction).then(|| rate(escalated, cases.len())),
    }
}

impl Report {
    pub fn new(model: &str, cases: Vec<CaseReport>) -> Report {
        let mut kinds = Vec::new();
        for kind in [Kind::Extraction, Kind::Chat, Kind::Bank, Kind::Quote] {
            let of_kind: Vec<&CaseReport> = cases.iter().filter(|c| c.kind == kind).collect();
            if !of_kind.is_empty() {
                kinds.push(summary(kind, &of_kind));
            }
        }
        let mut models = BTreeMap::new();
        let mut usage = Usage::default();
        for case in &cases {
            usage.add(&case.usage);
            for model in &case.models {
                *models.entry(model.clone()).or_insert(0) += 1;
            }
        }
        Report {
            model: model.to_string(),
            kinds,
            models,
            usage,
            cases,
        }
    }

    pub fn failed(&self) -> usize {
        let failed = self.cases.iter().filter(|c| c.result == Verdict::Fail);
        failed.count()
    }

    pub fn json(&self) -> AppResult<String> {
        serde_json::to_string_pretty(self).map_err(|error| AppError::Internal(error.to_string()))
    }

    pub fn text(&self) -> String {
        let mut lines = vec![format!("model: {}", self.model)];
        for kind in &self.kinds {
            let mut line = format!(
                "{}: {}/{} passed ({:.1}%)",
                kind.kind.as_str(),
                kind.passed,
                kind.cases,
                kind.pass_rate * 100.0
            );
            if let Some(escalation) = kind.escalation_rate {
                line.push_str(&format!(", escalation {:.1}%", escalation * 100.0));
            }
            lines.push(line);
        }
        let calls: Vec<String> = self
            .models
            .iter()
            .map(|(model, count)| format!("{model} x{count}"))
            .collect();
        lines.push(format!("calls: {}", calls.join(", ")));
        let usage = &self.usage;
        lines.push(format!(
            "usage: input {}, output {}, cache read {}, cache write {}",
            usage.input_tokens,
            usage.output_tokens,
            usage.cache_read_input_tokens,
            usage.cache_creation_input_tokens
        ));
        for case in &self.cases {
            let result = match case.result {
                Verdict::Pass => "pass",
                Verdict::Fail => "FAIL",
            };
            lines.push(format!("{result} {}", case.id));
            for difference in &case.difference {
                lines.push(format!("  {difference}"));
            }
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(id: &str, kind: Kind, result: Verdict, escalated: bool) -> CaseReport {
        CaseReport {
            id: id.into(),
            kind,
            result,
            difference: match result {
                Verdict::Pass => Vec::new(),
                Verdict::Fail => vec!["step 0: expected tool a, got b".into()],
            },
            error: None,
            calls: 1,
            escalated,
            models: vec!["m".into()],
            usage: Usage {
                input_tokens: 10,
                output_tokens: 2,
                cache_read_input_tokens: 3,
                cache_creation_input_tokens: 4,
            },
        }
    }

    #[test]
    fn r6_rates_and_totals_per_kind() {
        let report = Report::new(
            "replay",
            vec![
                case("e1", Kind::Extraction, Verdict::Pass, true),
                case("e2", Kind::Extraction, Verdict::Fail, false),
                case("e3", Kind::Extraction, Verdict::Pass, false),
                case("e4", Kind::Extraction, Verdict::Pass, true),
                case("b1", Kind::Bank, Verdict::Pass, false),
            ],
        );
        let kinds: Vec<(Kind, usize, usize, f64, Option<f64>)> = report
            .kinds
            .iter()
            .map(|k| (k.kind, k.cases, k.passed, k.pass_rate, k.escalation_rate))
            .collect();
        let expected = vec![
            (Kind::Extraction, 4, 3, 0.75, Some(0.5)),
            (Kind::Bank, 1, 1, 1.0, None),
        ];
        assert_eq!(kinds, expected);
        assert_eq!(report.failed(), 1);
        assert_eq!(report.models.get("m"), Some(&5));
        assert_eq!(report.usage.input_tokens, 50);
        assert_eq!(report.usage.cache_creation_input_tokens, 20);
        let text = report.text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "model: replay",
                "extraction: 3/4 passed (75.0%), escalation 50.0%",
                "bank: 1/1 passed (100.0%)",
                "calls: m x5",
                "usage: input 50, output 10, cache read 15, cache write 20",
                "pass e1",
                "FAIL e2",
                "  step 0: expected tool a, got b",
                "pass e3",
                "pass e4",
                "pass b1",
            ]
        );
        let json: serde_json::Value = serde_json::from_str(&report.json().unwrap()).unwrap();
        assert_eq!(json["cases"][1]["result"], "fail");
        assert_eq!(json["kinds"][0]["escalation_rate"], 0.5);
        assert_eq!(json["kinds"][1]["kind"], "bank");
    }
}
