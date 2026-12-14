mod account_mail;
mod admin;
mod eval;
mod freeze;
mod inbound;
mod reminders;
mod worker;

use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use ai::{ClaudeProvider, DemoProvider, SharedProvider};
use api::{BreachList, PasswordPolicy};
use config::settings::DATABASE_URL_VAR;
use config::{AiSettings, Environment, MailSettings, SecretUrl, Settings};
use db::Db;
use mail::MailSender;
use mail_transport::{Mailbox, SharedMailer};
use outbox::Registry;
use peppol::{PeppolSender, SharedAccessPoint};
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

const OPENAPI_USAGE: &str = "usage: server openapi <path>";

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if admin::is_reset_command(args.get(1).map(String::as_str)) {
        let rest = args.get(2..).unwrap_or_default();
        return ExitCode::from(admin::reset_password(rest).await);
    }
    if eval::is_eval_command(args.get(1).map(String::as_str)) {
        let lookup = |name: &str| std::env::var(name).ok();
        let rest = args.get(2..).unwrap_or_default();
        return ExitCode::from(eval::eval(rest, &lookup, &evals::cases_dir()).await);
    }
    let result = if is_openapi_command(args.get(1).map(String::as_str)) {
        write_openapi(args.get(2).map(String::as_str))
    } else {
        run().await
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            tracing::error!("{message}");
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn is_openapi_command(first_arg: Option<&str>) -> bool {
    first_arg == Some("openapi")
}

fn write_openapi(path: Option<&str>) -> Result<(), String> {
    let path = path.ok_or(OPENAPI_USAGE)?;
    let json = api::openapi::openapi_json()
        .map_err(|error| format!("cannot render the OpenAPI document: {error}"))?;
    std::fs::write(path, json).map_err(|error| format!("cannot write {path}: {error}"))
}

async fn run() -> Result<(), String> {
    let migrate_only = is_migrate_command(std::env::args().nth(1).as_deref());
    let (identity, settings) = match config::load() {
        Ok(loaded) => loaded,
        Err(error) => {
            if let Err(init_error) = tracing_subscriber::fmt()
                .with_writer(std::io::stderr)
                .try_init()
            {
                eprintln!("cannot initialize logging: {init_error}");
            }
            return Err(error.to_string());
        }
    };
    init_tracing(&settings)?;
    let breached = open_breach_list(settings.breached_passwords.as_deref())?;
    let policy = PasswordPolicy::new(identity.name.clone(), breached);
    let lookup = |name: &str| std::env::var(name).ok();
    let ai_settings =
        AiSettings::from_lookup(&lookup, settings.env).map_err(|error| error.to_string())?;
    let poll = config::peppol::poll_interval(&lookup).map_err(|error| error.to_string())?;
    let mail_settings = MailSettings::from_lookup(&lookup).map_err(|error| error.to_string())?;
    let mailer = mail_transport::mailer(&mail_settings)
        .map_err(|error| format!("cannot set up mail: {}", error.code()))?;
    let from = mail_settings.from_address().unwrap_or_default().to_string();
    let provider = ai_provider(&ai_settings)?;
    tracing::info!(
        "ai mode = {}, model = {}",
        provider.mode().as_str(),
        provider.model()
    );
    let bind = settings.bind;
    tracing::info!(name = %identity.name, slug = %identity.slug, env = ?settings.env, "starting");
    let url = settings
        .database_url
        .clone()
        .ok_or_else(|| format!("{DATABASE_URL_VAR} is not set"))?;
    let db = Db::connect(url.expose(), settings.db_max_connections)
        .await
        .map_err(|error| format!("cannot connect to database {url}: {error}"))?;
    if migrate_only {
        return migrate(&db, &url).await;
    }
    if migrates_on_start(settings.env) {
        migrate(&db, &url).await?;
    }
    let access_point = peppol::access_point(&settings.peppol);
    let account_mailer = mailer.clone();
    let account_from = Mailbox::address(&from);
    let registry = outbox_registry(&db, access_point.clone(), (mailer, from))?;
    let (stop, stopped) = watch::channel(false);
    let account_mail = match settings.data_key.clone() {
        Some(key) if account_mail::polls(&mail_settings) => {
            let outgoing = account_mail::Outgoing {
                key,
                mailer: account_mailer,
                from: account_from,
            };
            let interval = account_mail::INTERVAL;
            let poller = account_mail::run(db.clone(), outgoing, interval, stopped.clone());
            Some(tokio::spawn(poller))
        }
        _ => None,
    };
    let inbound = inbound::polls(&settings.peppol).then(|| {
        let poller = inbound::run(db.clone(), access_point.clone(), poll, stopped.clone());
        tokio::spawn(poller)
    });
    let scheduler = reminders::run(db.clone(), reminders::INTERVAL, stopped.clone());
    let reminders = tokio::spawn(scheduler);
    let outbox = tokio::spawn(worker::run(db.clone(), registry, settings.outbox, stopped));
    let state = api::AppState::new(identity, settings, Some(db))
        .with_ai(provider)
        .with_ai_settings(ai_settings)
        .with_password_policy(policy)
        .with_peppol(access_point);
    let router = api::build_router(state);
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|error| format!("cannot bind APP_BIND={bind}: {error}"))?;
    tracing::info!(address = %bind, "listening");
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        if let Err(error) = stop.send(true) {
            tracing::warn!(error = %error, "no background task received the stop signal");
        }
    })
    .await
    .map_err(|error| format!("server error: {error}"))?;
    if let Err(error) = outbox.await {
        tracing::error!(error = %error, "outbox worker failed");
    }
    if let Err(error) = reminders.await {
        tracing::error!(error = %error, "payment reminder scheduler failed");
    }
    if let Some(inbound) = inbound
        && let Err(error) = inbound.await
    {
        tracing::error!(error = %error, "peppol inbound poller failed");
    }
    if let Some(account_mail) = account_mail
        && let Err(error) = account_mail.await
    {
        tracing::error!(error = %error, "account mail poller failed");
    }
    tracing::info!("stopped");
    Ok(())
}

fn outbox_registry(
    db: &Db,
    access_point: SharedAccessPoint,
    (mailer, from): (SharedMailer, String),
) -> Result<Registry, String> {
    let peppol = PeppolSender::new(db.clone(), access_point);
    let mail = MailSender::new(db.clone(), mailer, from);
    Registry::new(vec![Arc::new(peppol), Arc::new(mail)]).map_err(|error| error.to_string())
}

fn open_breach_list(path: Option<&Path>) -> Result<Option<Arc<BreachList>>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let list = BreachList::open(path)
        .map_err(|error| format!("invalid breached password list {}: {error}", path.display()))?;
    tracing::info!(path = %path.display(), bytes = list.size(), "breached password list active");
    Ok(Some(Arc::new(list)))
}

fn ai_provider(settings: &AiSettings) -> Result<SharedProvider, String> {
    let claude = ClaudeProvider::new(settings)
        .map_err(|error| format!("cannot create the AI client: {error}"))?;
    Ok(match claude {
        Some(claude) => Arc::new(claude),
        None => Arc::new(DemoProvider),
    })
}

fn is_migrate_command(first_arg: Option<&str>) -> bool {
    first_arg == Some("migrate")
}

fn migrates_on_start(env: Environment) -> bool {
    matches!(env, Environment::Development | Environment::Test)
}

async fn migrate(db: &Db, url: &SecretUrl) -> Result<(), String> {
    db.migrate()
        .await
        .map_err(|error| format!("cannot migrate database {url}: {error}"))?;
    tracing::info!(database = %url, "migrations applied");
    freeze::freeze_legacy(db)
        .await
        .map_err(|error| format!("cannot freeze document totals: {error}"))?;
    Ok(())
}

fn init_tracing(settings: &Settings) -> Result<(), String> {
    let filter = EnvFilter::try_new(&settings.log)
        .map_err(|error| format!("invalid APP_LOG={:?}: {error}", settings.log))?;
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let result = if settings.is_production() {
        builder.json().try_init()
    } else {
        builder.try_init()
    };
    result.map_err(|error| format!("cannot initialize logging: {error}"))
}

#[derive(Debug, PartialEq, Eq)]
enum CtrlC {
    Received,
    HandlerFailed,
}

fn ctrl_c_outcome(result: std::io::Result<()>) -> CtrlC {
    match result {
        Ok(()) => CtrlC::Received,
        Err(error) => {
            tracing::warn!(error = %error, "cannot listen for Ctrl-C; waiting for the other shutdown signal");
            CtrlC::HandlerFailed
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if ctrl_c_outcome(tokio::signal::ctrl_c().await) == CtrlC::HandlerFailed {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutdown signal received");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_provider_is_live_with_a_key_and_demo_without() {
        let demo = ai_provider(&AiSettings::default()).unwrap();
        assert_eq!(demo.mode(), ai::Mode::Demo);
        assert_eq!(demo.model(), "demo");
        let settings = AiSettings {
            api_key: Some(config::SecretKey::new("test-key-not-real")),
            ..AiSettings::default()
        };
        let live = ai_provider(&settings).unwrap();
        assert_eq!(live.mode(), ai::Mode::Live);
        assert_eq!(live.model(), "claude-opus-5-5");
    }

    #[test]
    fn a_received_ctrl_c_stops_and_a_failed_handler_keeps_waiting() {
        assert_eq!(ctrl_c_outcome(Ok(())), CtrlC::Received);
        let failed = std::io::Error::other("no signal handler");
        assert_eq!(ctrl_c_outcome(Err(failed)), CtrlC::HandlerFailed);
    }

    #[test]
    fn only_a_first_argument_of_migrate_selects_migration() {
        assert!(is_migrate_command(Some("migrate")));
        for arg in [None, Some("serve"), Some("Migrate"), Some("")] {
            assert!(!is_migrate_command(arg), "{arg:?}");
        }
    }

    #[test]
    fn development_and_test_migrate_on_start_but_production_does_not() {
        assert!(migrates_on_start(Environment::Development));
        assert!(migrates_on_start(Environment::Test));
        assert!(!migrates_on_start(Environment::Production));
    }

    #[test]
    fn only_a_first_argument_of_openapi_selects_generation() {
        assert!(is_openapi_command(Some("openapi")));
        for arg in [None, Some("migrate"), Some("OpenApi"), Some("")] {
            assert!(!is_openapi_command(arg), "{arg:?}");
        }
    }

    #[test]
    fn openapi_writes_the_document_byte_for_byte() {
        let path = std::env::temp_dir().join(format!("openapi-{}.json", std::process::id()));
        let text = path.to_str().unwrap().to_string();
        assert_eq!(write_openapi(Some(&text)), Ok(()));
        let written = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(written, api::openapi::openapi_json().unwrap().into_bytes());
        assert!(!written.contains(&b'\r'));
    }

    #[test]
    fn openapi_without_a_path_reports_the_usage() {
        assert_eq!(write_openapi(None), Err(OPENAPI_USAGE.to_string()));
        assert_eq!(OPENAPI_USAGE, "usage: server openapi <path>");
    }

    #[test]
    fn openapi_write_errors_are_reported() {
        let dir = std::env::temp_dir().join(format!("missing-{}", std::process::id()));
        let path = dir.join("openapi.json");
        let text = path.to_str().unwrap().to_string();
        let error = write_openapi(Some(&text)).unwrap_err();
        assert!(
            error.starts_with(&format!("cannot write {text}: ")),
            "{error}"
        );
    }

    #[tokio::test]
    async fn r3_the_outbox_registry_holds_the_peppol_and_mail_senders() {
        let test_db = db::TestDb::create().await.unwrap();
        let access_point = peppol::access_point(&config::PeppolSettings::Disabled);
        let mailer = mail_transport::mailer(&MailSettings::Disabled).unwrap();
        let outgoing = (mailer, "billing@example.com".to_string());
        let registry = outbox_registry(test_db.db(), access_point, outgoing).unwrap();
        assert_eq!(registry.len(), 2);
        let topic = "peppol.transmission_queued";
        assert_eq!(registry.names_for(topic), ["peppol.sender"]);
        assert_eq!(registry.names_for("mail.queued"), ["mail.sender"]);
        test_db.drop_db().await.unwrap();
    }

    #[test]
    fn no_breach_list_is_opened_when_none_is_configured() {
        assert!(open_breach_list(None).unwrap().is_none());
    }

    #[test]
    fn a_valid_breach_list_is_opened_with_its_size() {
        let path = std::env::temp_dir().join(format!("breach-ok-{}.txt", std::process::id()));
        let text = format!("{}:3\n{}:1\n", "0".repeat(40), "F".repeat(40));
        std::fs::write(&path, &text).unwrap();
        let list = open_breach_list(Some(&path)).unwrap().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(list.size(), 86);
        assert_eq!(list.path(), path.as_path());
    }

    #[test]
    fn an_invalid_breach_list_is_a_startup_error_naming_the_path() {
        let path = std::env::temp_dir().join(format!("breach-bad-{}.txt", std::process::id()));
        std::fs::write(&path, "not a hash\n").unwrap();
        let error = open_breach_list(Some(&path)).unwrap_err();
        std::fs::remove_file(&path).unwrap();
        let expected = format!(
            "invalid breached password list {}: the first line is not 40 hex characters optionally followed by :count",
            path.display()
        );
        assert_eq!(error, expected);
    }
}
