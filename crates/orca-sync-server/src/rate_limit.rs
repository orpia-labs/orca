use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(60);
const PRUNE_THRESHOLD: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RateLimitBucket {
    Vault,
    Media,
    General,
}

#[derive(Debug)]
pub struct RateLimiter {
    vault_per_min: u32,
    media_per_min: u32,
    general_per_min: u32,
    buckets: Mutex<HashMap<(RateLimitBucket, String), VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn new(vault_per_min: u32, media_per_min: u32, general_per_min: u32) -> Self {
        Self {
            vault_per_min: vault_per_min.max(1),
            media_per_min: media_per_min.max(1),
            general_per_min: general_per_min.max(1),
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn check(&self, bucket: RateLimitBucket, user_id: &str) -> Result<(), u64> {
        self.check_at(bucket, user_id, Instant::now())
    }

    pub fn check_at(&self, bucket: RateLimitBucket, user_id: &str, now: Instant) -> Result<(), u64> {
        let limit = match bucket {
            RateLimitBucket::Vault => self.vault_per_min as usize,
            RateLimitBucket::Media => self.media_per_min as usize,
            RateLimitBucket::General => self.general_per_min as usize,
        };

        let mut map = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= PRUNE_THRESHOLD {
            map.retain(|_, q| {
                while let Some(&front) = q.front() {
                    if now.saturating_duration_since(front) >= WINDOW {
                        q.pop_front();
                    } else {
                        break;
                    }
                }
                !q.is_empty()
            });
        }

        let key = (bucket, user_id.to_string());
        let queue = map.entry(key).or_default();
        while let Some(&front) = queue.front() {
            if now.saturating_duration_since(front) >= WINDOW {
                queue.pop_front();
            } else {
                break;
            }
        }

        if queue.len() >= limit {
            let oldest = *queue.front().unwrap_or(&now);
            let elapsed = now.saturating_duration_since(oldest);
            let remaining = WINDOW.saturating_sub(elapsed);
            let retry_after = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
            return Err(retry_after.max(1));
        }

        queue.push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliding_window_throttles_and_recovers_after_60s() {
        let limiter = RateLimiter::new(2, 3, 5);
        let start = Instant::now();
        assert!(limiter.check_at(RateLimitBucket::Vault, "u1", start).is_ok());
        assert!(limiter
            .check_at(RateLimitBucket::Vault, "u1", start + Duration::from_secs(10))
            .is_ok());
        let retry = limiter
            .check_at(RateLimitBucket::Vault, "u1", start + Duration::from_secs(15))
            .expect_err("third call within 60s must be throttled");
        assert_eq!(retry, 45);
        // Separate user & bucket remain unaffected.
        assert!(limiter
            .check_at(RateLimitBucket::Vault, "u2", start + Duration::from_secs(15))
            .is_ok());
        assert!(limiter
            .check_at(RateLimitBucket::Media, "u1", start + Duration::from_secs(15))
            .is_ok());
        // After 60s from oldest call, slot opens again.
        assert!(limiter
            .check_at(RateLimitBucket::Vault, "u1", start + Duration::from_secs(60))
            .is_ok());
    }
}
