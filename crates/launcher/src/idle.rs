//! The helper ends when nothing has called it for a while, never during a call.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub struct Idle {
    state: Mutex<State>,
}

struct State {
    calls: usize,
    since: Instant,
}

/// Held for as long as a call runs.
pub struct Busy(Arc<Idle>);

impl Default for Idle {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                calls: 0,
                since: Instant::now(),
            }),
        }
    }
}

impl Idle {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn call(self: &Arc<Self>) -> Busy {
        self.state().calls += 1;
        Busy(self.clone())
    }

    /// Returns when no call has run for `idle`.
    pub async fn wait(&self, idle: Duration) {
        loop {
            let left = {
                let state = self.state();
                if state.calls > 0 {
                    idle.max(Duration::from_millis(10))
                } else {
                    idle.saturating_sub(state.since.elapsed())
                }
            };
            if left.is_zero() {
                return;
            }
            tokio::time::sleep(left).await;
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.calls -= 1;
        state.since = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::timeout;

    #[tokio::test]
    async fn a_call_in_progress_is_not_cut_off() {
        let idle = Arc::new(Idle::default());
        let call = idle.call();
        let short = Duration::from_millis(30);
        assert!(timeout(short * 5, idle.wait(short)).await.is_err());
        drop(call);
        let ended = std::time::Instant::now();
        timeout(Duration::from_secs(2), idle.wait(short))
            .await
            .unwrap();
        assert!(
            ended.elapsed() >= short,
            "idle counts from the end of a call"
        );
    }
}
