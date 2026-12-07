use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use catalog_sync::{Catalog, Client, apply, plan};
use clap::{Parser, Subcommand};

/// Syncs a tenant's features, feature properties, the metrics features count, products and resource
/// types from a catalog file (API v2).
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Checks the file alone, without calling the API.
    Validate(File),
    /// Prints what `apply` would change.
    Plan {
        #[command(flatten)]
        target: Target,
        /// Exits with 2 when the tenant differs from the file.
        #[arg(long)]
        check: bool,
        /// Also archives what the file no longer names but products, and replaces a feature whose
        /// type or level changed.
        #[arg(long)]
        prune: bool,
    },
    /// Writes the changes `plan` prints. Refuses to run while there are conflicts.
    Apply {
        #[command(flatten)]
        target: Target,
        /// Also archives what the file no longer names but products, and replaces a feature whose
        /// type or level changed.
        #[arg(long)]
        prune: bool,
    },
}

#[derive(clap::Args)]
struct File {
    #[arg(long)]
    file: PathBuf,
}

#[derive(clap::Args)]
struct Target {
    #[command(flatten)]
    file: File,
    #[arg(long, env = "METEROID_API_URL")]
    url: String,
    #[arg(long, env = "METEROID_API_KEY", hide_env_values = true)]
    api_key: String,
}

fn load(file: &File) -> anyhow::Result<Catalog> {
    let text = std::fs::read_to_string(&file.file)
        .with_context(|| format!("reading {}", file.file.display()))?;
    Ok(Catalog::parse(&text)?)
}

#[tokio::main]
async fn main() -> anyhow::Result<ExitCode> {
    match Cli::parse().command {
        Command::Validate(file) => {
            let resolved = load(&file)?.resolve()?;
            println!(
                "{} features, {} metrics, valid.",
                resolved.features.len(),
                resolved.metrics.len()
            );
            for skipped in resolved.skipped {
                println!(
                    "  note: {}: {}'s row left out, {}",
                    skipped.feature, skipped.source, skipped.reason
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Plan {
            target,
            check,
            prune,
        } => {
            let catalog = load(&target.file)?;
            let plan = plan(&Client::new(&target.url, &target.api_key), &catalog, prune).await?;
            print!("{plan}");
            Ok(if check && !plan.is_empty() {
                ExitCode::from(2)
            } else {
                ExitCode::SUCCESS
            })
        }
        Command::Apply { target, prune } => {
            let catalog = load(&target.file)?;
            let client = Client::new(&target.url, &target.api_key);
            let plan = plan(&client, &catalog, prune).await?;
            if !plan.conflicts.is_empty() {
                print!("{plan}");
                anyhow::bail!("conflicts to resolve by hand first");
            }
            apply(&client, &plan).await?;
            Ok(ExitCode::SUCCESS)
        }
    }
}
