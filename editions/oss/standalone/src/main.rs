use common_build_info::BuildInfo;
use meteroid_app::services::instance_telemetry;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let build_info = BuildInfo::set(env!("CARGO_BIN_NAME"));
    println!("Starting {build_info}");
    instance_telemetry::set_release_version(option_env!("METEROID_VERSION"));
    meteroid::run::run_standalone(meteroid_edition_oss::modules).await
}
