//! The `thalia` program: `serve` (the default) and `migrate`.

use std::time::Duration;

use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use thalia::config::Config;
use thalia::state::AppState;

#[derive(Parser)]
#[command(name = "thalia", version, about = "Thalia media server")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the API (the default).
    Serve(Config),
    /// Migrate the database and exit.
    Migrate(Config),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Migrate(config)) => {
            init_logging(None);
            let db = thalia::db::connect(&config.database_path(), 1).await?;
            thalia::db::migrate::run(&db).await
        }
        Some(Command::Serve(config)) => serve(config).await,
        None => serve(Config::parse_from_env()).await,
    }
}

fn init_logging(log_dir: Option<&std::path::Path>) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    thalia::logs::init(filter, log_dir);
}

async fn serve(config: Config) -> anyhow::Result<()> {
    init_logging(Some(&config.data_dir.join("logs")));
    anyhow::ensure!(
        config.web_app_dir.join("index.html").is_file(),
        "no web UI in {}: run `trunk build --release` in webapp/, or set THALIA_WEB_APP_DIR to \
         where it was built",
        config.web_app_dir.display()
    );
    thalia::probe::load_libraries(&config.native_dir())?;
    let db = thalia::db::connect(&config.database_path(), config.pool_size).await?;
    thalia::db::migrate::run(&db).await?;

    let addr = std::net::SocketAddr::new(config.listen_address, config.port);
    let stop = stop_signal()?;
    let state = AppState::new(config, db);
    let shutdown = state.shutdown.clone();
    state.start().await?;

    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "serving");
    // Once serving: an app that finds the server can reach it.
    state.discovery.announce();
    let server = axum::serve(
        listener,
        thalia::web::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown.clone().cancelled_owned());
    tokio::spawn({
        let shutdown = shutdown.clone();
        async move {
            stop.await;
            shutdown.cancel();
        }
    });
    tokio::select! {
        served = server.into_future() => served?,
        // A download or a playing stream would otherwise hold the server open for hours.
        () = async {
            shutdown.cancelled().await;
            tokio::time::sleep(DRAIN).await;
        } => tracing::warn!("requests still open after {DRAIN:?}; stopping anyway"),
    }
    Ok(())
}

/// How long open requests get to finish once asked to stop: under `docker stop`'s 10 seconds.
const DRAIN: Duration = Duration::from_secs(5);

/// Resolves on Ctrl+C, or on SIGTERM, which `systemctl stop` and `docker stop` send.
#[cfg(unix)]
fn stop_signal() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
    })
}

/// Resolves on Ctrl+C.
#[cfg(windows)]
fn stop_signal() -> std::io::Result<impl Future<Output = ()>> {
    let mut interrupt = tokio::signal::windows::ctrl_c()?;
    Ok(async move {
        interrupt.recv().await;
    })
}

trait FromEnv {
    fn parse_from_env() -> Self;
}

impl FromEnv for Config {
    /// `thalia` with no subcommand: `serve`, configured from the environment.
    fn parse_from_env() -> Self {
        #[derive(Parser)]
        struct Only {
            #[command(flatten)]
            config: Config,
        }
        Only::parse_from(["thalia"]).config
    }
}
