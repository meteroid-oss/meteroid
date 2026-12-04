use crate::logging::init_regular_logging;
use common_config::telemetry::TelemetryConfig;

pub fn init(cfg: &TelemetryConfig) {
    cfg.set_otel_env_vars();
    // Reports are logged as text, where the log layer escapes their styling into `\x1b[1m`.
    error_stack::Report::set_color_mode(error_stack::fmt::ColorMode::None);

    if cfg.tracing_enabled {
        crate::otel::init_otel_tracing_and_logging();
    } else {
        init_regular_logging();
    }

    if cfg.metrics_enabled {
        let _ = crate::otel::init_meter_provider(cfg);
    }
}
