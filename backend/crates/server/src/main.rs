use std::net::SocketAddr;
use std::process::ExitCode;

use config::settings::DATABASE_URL_VAR;
use config::{Environment, SecretUrl, Settings};
use db::Db;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            tracing::error!("{message}");
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let migrate_only = is_migrate_command(std::env::args().nth(1).as_deref());
    let (identity, settings) = match config::load() {
        Ok(loaded) => loaded,
        Err(error) => {
            let _ = tracing_subscriber::fmt()
                .with_writer(std::io::stderr)
                .try_init();
            return Err(error.to_string());
        }
    };
    init_tracing(&settings)?;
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
    let router = api::build_router(api::AppState::new(identity, settings, Some(db)));
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|error| format!("cannot bind APP_BIND={bind}: {error}"))?;
    tracing::info!(address = %bind, "listening");
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .map_err(|error| format!("server error: {error}"))?;
    tracing::info!("stopped");
    Ok(())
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

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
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
}
