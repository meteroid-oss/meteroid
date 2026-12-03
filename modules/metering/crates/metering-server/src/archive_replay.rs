//! `metering-api archive-replay --since <RFC 3339> [--until <RFC 3339>] [--dry-run]`: produces
//! the events archive's records of that window back into the raw topic (ADR-0027).

use chrono::{DateTime, Utc};
use metering::archive::Archive;
use metering::archive::replay::{self, DryRun, KafkaSink, Window};
use metering::config::Config;
use rdkafka::producer::FutureProducer;
use std::error::Error;

pub const COMMAND: &str = "archive-replay";

const USAGE: &str =
    "usage: metering-api archive-replay --since <RFC 3339> [--until <RFC 3339>] [--dry-run]";

#[derive(Debug, PartialEq)]
struct Args {
    window: Window,
    dry_run: bool,
}

fn parse(args: impl IntoIterator<Item = String>, now: DateTime<Utc>) -> Result<Args, String> {
    let mut since = None;
    let mut until = None;
    let mut dry_run = false;
    let mut args = args.into_iter();
    let time = |value: Option<String>| {
        let value = value.ok_or(USAGE)?;
        DateTime::parse_from_rfc3339(&value)
            .map(|t| t.with_timezone(&Utc))
            .map_err(|e| format!("{value}: {e}"))
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--since" => since = Some(time(args.next())?),
            "--until" => until = Some(time(args.next())?),
            "--dry-run" => dry_run = true,
            _ => return Err(USAGE.to_string()),
        }
    }
    let window = Window {
        since: since.ok_or(USAGE)?,
        until: until.unwrap_or(now),
    };
    if window.since >= window.until {
        return Err("--since must be before --until".to_string());
    }
    Ok(Args { window, dry_run })
}

pub async fn run(
    config: &Config,
    args: impl IntoIterator<Item = String>,
) -> Result<(), Box<dyn Error>> {
    let Args { window, dry_run } = parse(args, Utc::now())?;
    let archive = Archive::open(&config.archive)?.ok_or("EVENTS_ARCHIVE_URL is not set")?;
    let topic = config.kafka.kafka_raw_topic.clone();

    let runs = replay::plan(&archive, &topic, window).await?;
    log::info!(
        "Replaying {} to {} from {} partition runs into {topic}{}",
        window.since,
        window.until,
        runs.len(),
        if dry_run { " (dry run)" } else { "" }
    );

    let summary = if dry_run {
        let mut sink = DryRun::default();
        let summary = replay::replay(&archive, &runs, window, &mut sink).await?;
        log::info!("Records per source partition: {:?}", sink.per_partition);
        summary
    } else {
        let producer: FutureProducer = config.kafka.to_client_config().create()?;
        let mut sink = KafkaSink::new(producer, topic);
        replay::replay(&archive, &runs, window, &mut sink).await?
    };
    log::info!("Replay done: {summary:?}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn until_defaults_to_now() {
        let now = at("2026-11-25T12:00:00Z");
        let parsed = parse(
            args(&["--since", "2026-11-24T01:30:00+01:00", "--dry-run"]),
            now,
        );
        assert_eq!(
            parsed,
            Ok(Args {
                window: Window {
                    since: at("2026-11-24T00:30:00Z"),
                    until: now
                },
                dry_run: true
            })
        );
    }

    #[test]
    fn a_window_needs_its_start_before_its_end() {
        let now = at("2026-11-25T12:00:00Z");
        assert!(parse(args(&[]), now).is_err());
        assert!(parse(args(&["--since", "2026-11-26T00:00:00Z"]), now).is_err());
        assert!(parse(args(&["--since", "yesterday"]), now).is_err());
    }
}
