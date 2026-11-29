//! Token-bucket rate limiting over a pluggable backend shared by every replica. Without a
//! backend every request is allowed.

mod config;

pub mod middleware;

use std::sync::Arc;
use std::time::UNIX_EPOCH;

pub use config::{RateLimitConfig, RateLimitResult};

pub type RateLimitBackendError = Box<dyn std::error::Error + Send + Sync>;

/// The most buckets one grant takes: a larger batch would leave its bucket in debt for longer than
/// that many refills, locking its caller out meanwhile, so it is refused whole, to be split.
pub const MAX_GRANT_BUCKETS: f64 = 10.0;

/// A batch above [`MAX_GRANT_BUCKETS`] buckets: `max` tokens is the most one grant takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchTooLarge {
    pub max: u64,
}

/// Where the buckets live.
#[async_trait::async_trait]
pub trait RateLimitBackend: Send + Sync {
    /// Takes `tokens` from the bucket at `key` atomically; negative `tokens` give them back. More
    /// tokens than the capacity are granted once the bucket is full, leaving it in debt.
    async fn try_check_n(
        &self,
        key: &str,
        config: &RateLimitConfig,
        tokens: f64,
    ) -> Result<RateLimitResult, RateLimitBackendError>;
}

/// Clone is cheap: the backend is shared.
#[derive(Clone, Default)]
pub struct RateLimiter {
    backend: Option<Arc<dyn RateLimitBackend>>,
    config: RateLimitConfig,
}

impl RateLimiter {
    pub fn new(backend: Arc<dyn RateLimitBackend>, config: RateLimitConfig) -> Self {
        Self {
            backend: Some(backend),
            config,
        }
    }

    /// Derive a new limiter that shares the same backend but enforces a different
    /// rate limit configuration.
    pub fn with_config(&self, config: RateLimitConfig) -> Self {
        Self {
            backend: self.backend.clone(),
            config,
        }
    }

    /// Check whether this request should be allowed, consuming 1 token.
    pub async fn check<K: ToString>(&self, key: K) -> RateLimitResult {
        self.check_n(key, 1.0).await
    }

    /// A backend error allows the request. A batch larger than the capacity is granted when the
    /// bucket is full, so its `retry_after` is always one a retry can meet.
    pub async fn check_n<K: ToString>(&self, key: K, tokens: f64) -> RateLimitResult {
        let Some(backend) = &self.backend else {
            return self.allowed();
        };
        match backend
            .try_check_n(&self.full_key(key), &self.config, tokens)
            .await
        {
            Ok(result) => result,
            Err(e) => {
                tracing::error!("Rate limit backend error: {e}. Allowing request.");
                self.allowed()
            }
        }
    }

    /// [`Self::check_n`] for a batch, refused whole above [`MAX_GRANT_BUCKETS`] buckets while a
    /// backend enforces the limit: its `retry_after` would be too long to wait for.
    pub async fn check_batch<K: ToString>(
        &self,
        key: K,
        tokens: f64,
    ) -> Result<RateLimitResult, BatchTooLarge> {
        if self.backend.is_some()
            && let Some(max) = over_grant(&self.config, tokens)
        {
            return Err(BatchTooLarge { max });
        }
        Ok(self.check_n(key, tokens).await)
    }

    /// `check` for a caller that must not fail open: None when no answer could be had (no
    /// backend, or a backend error), so it can fall back to its own count.
    pub async fn try_check<K: ToString>(&self, key: K) -> Option<RateLimitResult> {
        let backend = self.backend.as_ref()?;
        match backend
            .try_check_n(&self.full_key(key), &self.config, 1.0)
            .await
        {
            Ok(result) => Some(result),
            Err(e) => {
                tracing::error!("Rate limit backend error: {e}. Falling back.");
                None
            }
        }
    }

    fn full_key<K: ToString>(&self, key: K) -> String {
        match &self.config.bucket {
            Some(bucket) => format!("{}:{}", bucket, key.to_string()),
            None => key.to_string(),
        }
    }

    fn allowed(&self) -> RateLimitResult {
        let limit = self.config.capacity as u64;
        RateLimitResult::Allowed {
            limit,
            remaining: limit,
            reset: UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() + self.config.window_seconds,
        }
    }

    /// Gives back one token taken by `check`; the bucket's next refill caps it at its capacity.
    pub async fn refund<K: ToString>(&self, key: K) {
        self.check_n(key, -1.0).await;
    }

    pub fn config(&self) -> &RateLimitConfig {
        &self.config
    }

    /// Returns `true` if a backend is installed.
    pub fn is_enabled(&self) -> bool {
        self.backend.is_some()
    }
}

/// The most tokens one grant takes under `config`, when `tokens` is above it.
fn over_grant(config: &RateLimitConfig, tokens: f64) -> Option<u64> {
    let max = config.capacity * MAX_GRANT_BUCKETS;
    (tokens > max).then_some(max as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_takes_at_most_ten_buckets() {
        let config = RateLimitConfig::per_second(100);
        assert_eq!(over_grant(&config, 150.0), None, "debt within the cap");
        assert_eq!(over_grant(&config, 1_000.0), None);
        assert_eq!(over_grant(&config, 1_001.0), Some(1_000));
        assert_eq!(over_grant(&config, -1.0), None, "a refund");
    }
}
