//! The `thalia` program: `serve` (the default), `migrate`, and `probe-worker` (what the server
//! runs as its probe subprocesses).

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
    /// Probe media files for the server: requests on stdin, answers on stdout. Not run by hand.
    ProbeWorker,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::ProbeWorker) => thalia::probe::worker_main(),
        Some(Command::Migrate(config)) => {
            init_logging(None);
            let db = thalia::db::connect(&config.database_path, 1).await?;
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
    init_logging(Some(&config.data_dir().join("logs")));
    let db = thalia::db::connect(&config.database_path, config.pool_size).await?;
    thalia::db::migrate::run(&db).await?;

    let addr = std::net::SocketAddr::new(config.listen_address, config.port);
    let state = AppState::new(config, db);
    state.start().await?;

    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "serving");
    // Once serving: an app that finds the server can reach it.
    thalia::discovery::announce(&state);
    axum::serve(
        listener,
        thalia::web::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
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
