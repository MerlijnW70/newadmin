use std::path::{Path, PathBuf};

use ai::ClaudeProvider;
use config::{AiSettings, Environment};
use evals::{Plan, Report, Source, load_cases, run_cases};

pub const USAGE: &str = "usage: server eval [--live [--model <id>] [--record]] [--out <file>]";
pub const NO_KEY: &str = "server eval --live needs the API key in APP_ANTHROPIC_API_KEY";
pub const RECORD_NEEDS_LIVE: &str = "--record only works together with --live";
pub const MODEL_NEEDS_LIVE: &str = "--model only works together with --live";
pub const WARNING: &str = "warning: live mode calls the paid Anthropic API; it sends only the \
     fictional case data";
pub const PASSED: u8 = 0;
pub const FAILED: u8 = 1;
pub const ERROR: u8 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Args {
    pub live: bool,
    pub model: Option<String>,
    pub record: bool,
    pub out: Option<PathBuf>,
}

pub fn is_eval_command(first_arg: Option<&str>) -> bool {
    first_arg == Some("eval")
}

pub fn parse(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--live" => parsed.live = true,
            "--record" => parsed.record = true,
            "--model" => parsed.model = Some(rest.next().ok_or(USAGE)?.clone()),
            "--out" => parsed.out = Some(PathBuf::from(rest.next().ok_or(USAGE)?)),
            _ => return Err(USAGE.to_string()),
        }
    }
    if parsed.record && !parsed.live {
        return Err(RECORD_NEEDS_LIVE.to_string());
    }
    if parsed.model.is_some() && !parsed.live {
        return Err(MODEL_NEEDS_LIVE.to_string());
    }
    Ok(parsed)
}

pub fn unbudgeted(settings: AiSettings) -> AiSettings {
    AiSettings {
        daily_token_budget: None,
        ..settings
    }
}

pub fn live_settings(
    lookup: &dyn Fn(&str) -> Option<String>,
    model: Option<&str>,
) -> Result<AiSettings, String> {
    let mut settings =
        AiSettings::from_lookup(lookup, Environment::Development).map_err(|e| e.to_string())?;
    if settings.api_key.is_none() {
        return Err(NO_KEY.to_string());
    }
    if let Some(model) = model {
        settings.model = model.to_string();
        settings.extract_model_small = model.to_string();
        settings.extract_model_large = model.to_string();
    }
    Ok(unbudgeted(settings))
}

pub fn exit_code(report: &Report) -> u8 {
    if report.failed() == 0 { PASSED } else { FAILED }
}

async fn report(
    args: &Args,
    lookup: &dyn Fn(&str) -> Option<String>,
    dir: &Path,
) -> Result<Report, String> {
    let cases = load_cases(dir).map_err(|error| error.to_string())?;
    if !args.live {
        let plan = Plan {
            cases_dir: dir.to_path_buf(),
            settings: unbudgeted(AiSettings::default()),
            source: Source::Replay,
            record: None,
        };
        return run_cases(&plan, &cases).await.map_err(|e| e.to_string());
    }
    eprintln!("{WARNING}");
    let settings = live_settings(lookup, args.model.as_deref())?;
    let provider = ClaudeProvider::new(&settings)
        .map_err(|error| error.to_string())?
        .ok_or(NO_KEY)?;
    let plan = Plan {
        cases_dir: dir.to_path_buf(),
        settings,
        source: Source::Live(&provider),
        record: args.record.then(|| dir.to_path_buf()),
    };
    run_cases(&plan, &cases).await.map_err(|e| e.to_string())
}

pub async fn eval(args: &[String], lookup: &dyn Fn(&str) -> Option<String>, dir: &Path) -> u8 {
    let outcome = match parse(args) {
        Ok(args) => report(&args, lookup, dir)
            .await
            .map(|report| (args, report)),
        Err(message) => Err(message),
    };
    let (args, report) = match outcome {
        Ok(found) => found,
        Err(message) => {
            eprintln!("error: {message}");
            return ERROR;
        }
    };
    println!("{}", report.text());
    if let Some(out) = &args.out {
        let written = report
            .json()
            .map_err(|error| error.to_string())
            .and_then(|json| std::fs::write(out, json).map_err(|error| error.to_string()));
        if let Err(message) = written {
            eprintln!("error: cannot write {}: {message}", out.display());
            return ERROR;
        }
    }
    exit_code(&report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| arg.to_string()).collect()
    }

    fn lookup(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{name}-{}", uuid_like()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn uuid_like() -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("{}-{nanos}", std::process::id())
    }

    fn copy_case(dir: &Path, file: &str, change: impl Fn(&mut serde_json::Value)) {
        for kind in ["extraction", "chat", "bank", "quote", "fixtures"] {
            std::fs::create_dir_all(dir.join(kind)).unwrap();
        }
        let source = evals::cases_dir().join(file);
        let mut case: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap();
        change(&mut case);
        std::fs::write(dir.join(file), case.to_string()).unwrap();
    }

    #[test]
    fn r8_only_a_first_argument_of_eval_selects_the_evals() {
        assert!(is_eval_command(Some("eval")));
        for arg in [None, Some("evals"), Some("Eval"), Some("openapi"), Some("")] {
            assert!(!is_eval_command(arg), "{arg:?}");
        }
    }

    #[test]
    fn r8_arguments_parse() {
        assert_eq!(parse(&[]), Ok(Args::default()));
        let all = strings(&["--live", "--model", "m-1", "--record", "--out", "r.json"]);
        let expected = Args {
            live: true,
            model: Some("m-1".into()),
            record: true,
            out: Some(PathBuf::from("r.json")),
        };
        assert_eq!(parse(&all), Ok(expected));
        let out = parse(&strings(&["--out", "x.json"])).unwrap();
        assert_eq!(out.out, Some(PathBuf::from("x.json")));
        assert!(!out.live && !out.record && out.model.is_none());
    }

    #[test]
    fn r8_invalid_arguments_are_refused() {
        for args in [
            &["--live", "--model"][..],
            &["--out"],
            &["--fast"],
            &["live"],
        ] {
            assert_eq!(parse(&strings(args)), Err(USAGE.to_string()), "{args:?}");
        }
        let record = parse(&strings(&["--record"]));
        assert_eq!(
            record,
            Err("--record only works together with --live".into())
        );
        let model = parse(&strings(&["--model", "m"]));
        assert_eq!(model, Err("--model only works together with --live".into()));
        assert_eq!(
            USAGE,
            "usage: server eval [--live [--model <id>] [--record]] [--out <file>]"
        );
    }

    #[test]
    fn r8_live_settings_need_the_key_and_follow_the_model() {
        let missing = live_settings(&lookup(&[]), Some("m"));
        assert_eq!(missing, Err(NO_KEY.to_string()));
        let keyed = &lookup(&[
            ("APP_ANTHROPIC_API_KEY", "test-key-not-real"),
            ("APP_AI_EXTRACT_MODEL_SMALL", "small-x"),
            ("APP_AI_EXTRACT_MODEL_LARGE", "large-x"),
        ]);
        let configured = live_settings(keyed, None).unwrap();
        let models = (
            configured.model.as_str(),
            configured.extract_model_small.as_str(),
            configured.extract_model_large.as_str(),
        );
        assert_eq!(models, ("claude-opus-5-5", "small-x", "large-x"));
        assert_eq!(configured.daily_token_budget, None);
        let replay = unbudgeted(AiSettings::default());
        assert_eq!(replay.daily_token_budget, None);
        assert_eq!(replay.model, AiSettings::default().model);
        let chosen = live_settings(keyed, Some("m-2")).unwrap();
        let models = (
            chosen.model.as_str(),
            chosen.extract_model_small.as_str(),
            chosen.extract_model_large.as_str(),
        );
        assert_eq!(models, ("m-2", "m-2", "m-2"));
        let bad = live_settings(&lookup(&[("APP_AI_MAX_TOKENS", "1")]), None).unwrap_err();
        assert!(bad.contains("APP_AI_MAX_TOKENS"), "{bad}");
    }

    #[tokio::test]
    async fn r8_usage_errors_and_a_missing_key_exit_with_2() {
        let dir = evals::cases_dir();
        let none = &lookup(&[]);
        assert_eq!(eval(&strings(&["--record"]), none, &dir).await, ERROR);
        assert_eq!(eval(&strings(&["--live"]), none, &dir).await, ERROR);
        let missing = temp_dir("eval-missing");
        assert_eq!(eval(&[], none, &missing).await, ERROR);
        std::fs::remove_dir_all(missing).unwrap();
        assert_eq!((PASSED, FAILED, ERROR), (0, 1, 2));
    }

    #[tokio::test]
    async fn r8_replay_passes_with_0_writes_the_report_and_fails_with_1() {
        let dir = temp_dir("eval-replay");
        copy_case(&dir, "chat/chat-nl-create-client.json", |_| {});
        let out = dir.join("report.json");
        let args = strings(&["--out", out.to_str().unwrap()]);
        assert_eq!(eval(&args, &lookup(&[]), &dir).await, PASSED);
        let report: Report = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!((report.model.as_str(), report.cases.len()), ("replay", 1));
        assert_eq!(exit_code(&report), PASSED);
        copy_case(&dir, "chat/chat-nl-create-client.json", |case| {
            case["expected"] = serde_json::json!("no_proposal");
        });
        assert_eq!(eval(&[], &lookup(&[]), &dir).await, FAILED);
        let unwritable = dir.join("missing").join("report.json");
        let args = strings(&["--out", unwritable.to_str().unwrap()]);
        assert_eq!(eval(&args, &lookup(&[]), &dir).await, ERROR);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn r8_live_uses_the_given_model_and_records_nothing_without_responses() {
        let dir = temp_dir("eval-live");
        copy_case(&dir, "chat/chat-en-create-client.json", |_| {});
        let before = std::fs::read(dir.join("chat/chat-en-create-client.json")).unwrap();
        let out = dir.join("live.json");
        let args = strings(&[
            "--live",
            "--model",
            "m-3",
            "--record",
            "--out",
            out.to_str().unwrap(),
        ]);
        let closed = &lookup(&[
            ("APP_ANTHROPIC_API_KEY", "test-key-not-real"),
            ("APP_ANTHROPIC_BASE_URL", "http://127.0.0.1:9"),
        ]);
        assert_eq!(eval(&args, closed, &dir).await, FAILED);
        let report: Report = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(report.model, "m-3");
        assert_eq!(report.cases[0].models, ["m-3"]);
        assert_eq!(
            report.cases[0].error.as_deref(),
            Some("service unavailable")
        );
        let after = std::fs::read(dir.join("chat/chat-en-create-client.json")).unwrap();
        assert_eq!(before, after);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
