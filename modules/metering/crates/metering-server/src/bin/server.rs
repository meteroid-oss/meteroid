use envconfig::Envconfig;

use common_build_info::BuildInfo;
use common_logging::telemetry;
use metering::config::Config;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    match dotenvy::dotenv() {
        Err(error) if error.not_found() => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Ok(()),
    }?;

    let build_info = BuildInfo::set(env!("CARGO_BIN_NAME"));
    println!("Starting {build_info}");

    let config = Config::init_from_env()?;

    telemetry::init(&config.common.telemetry);

    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some(metering_server::archive_replay::COMMAND) {
        return metering_server::archive_replay::run(&config, args).await;
    }

    let server = metering_server::server::start_server(config);

    // Stops on SIGINT or SIGTERM, after writing what it still holds.
    server.await
}
