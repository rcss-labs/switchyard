//! Short-lived admin tokens issued by `admin.unlock`.

use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

const MAX_LIVE_TOKENS: usize = 64;

pub struct AdminTokens {
    ttl: Duration,
    clock: Clock,
    tokens: Mutex<HashMap<String, DateTime<Utc>>>,
}

impl AdminTokens {
    pub fn new(ttl: std::time::Duration, clock: Clock) -> Self {
        Self {
            ttl: Duration::from_std(ttl).unwrap_or_else(|_| Duration::minutes(5)),
            clock,
            tokens: Mutex::new(HashMap::new()),
        }
    }

    pub fn system(ttl: std::time::Duration) -> Self {
        Self::new(ttl, Arc::new(Utc::now))
    }

    /// Issues a token with 256 random bits (two v4 UUIDs, which use the OS CSPRNG).
    pub fn issue(&self) -> (String, DateTime<Utc>) {
        let now = (self.clock)();
        let expires = now + self.ttl;
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let mut tokens = self.tokens.lock().unwrap();
        tokens.retain(|_, exp| *exp > now);
        if tokens.len() >= MAX_LIVE_TOKENS {
            // Drop the oldest so a client that unlocks in a loop cannot grow memory.
            if let Some(oldest) = tokens
                .iter()
                .min_by_key(|(_, e)| **e)
                .map(|(t, _)| t.clone())
            {
                tokens.remove(&oldest);
            }
        }
        tokens.insert(token.clone(), expires);
        (token, expires)
    }

    pub fn verify(&self, token: &str) -> bool {
        let now = (self.clock)();
        let mut tokens = self.tokens.lock().unwrap();
        tokens.retain(|_, exp| *exp > now);
        tokens.contains_key(token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering};

    fn fake_clock() -> (Clock, Arc<AtomicI64>) {
        let offset = Arc::new(AtomicI64::new(0));
        let base = Utc::now();
        let o = offset.clone();
        (
            Arc::new(move || base + Duration::seconds(o.load(Ordering::SeqCst))),
            offset,
        )
    }

    #[test]
    fn token_is_valid_until_it_expires() {
        let (clock, offset) = fake_clock();
        let tokens = AdminTokens::new(std::time::Duration::from_secs(300), clock);
        let (t, _) = tokens.issue();
        assert!(tokens.verify(&t));
        offset.store(299, Ordering::SeqCst);
        assert!(tokens.verify(&t));
        offset.store(300, Ordering::SeqCst);
        assert!(!tokens.verify(&t));
    }

    #[test]
    fn unknown_and_empty_tokens_fail() {
        let tokens = AdminTokens::system(std::time::Duration::from_secs(300));
        assert!(!tokens.verify(""));
        assert!(!tokens.verify("guess"));
    }

    #[test]
    fn tokens_are_unique_and_bounded() {
        let tokens = AdminTokens::system(std::time::Duration::from_secs(300));
        let first = tokens.issue().0;
        for _ in 0..200 {
            assert_ne!(tokens.issue().0, first);
        }
        assert!(tokens.tokens.lock().unwrap().len() <= MAX_LIVE_TOKENS);
    }
}
