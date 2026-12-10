use std::process::ExitCode;

use config::Settings;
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
    let router = api::build_router(api::AppState::new(identity, settings));
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|error| format!("cannot bind APP_BIND={bind}: {error}"))?;
    tracing::info!(address = %bind, "listening");
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|error| format!("server error: {error}"))?;
    tracing::info!("stopped");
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
