//! The helper ends when nothing has called it for a while: never during a call, not while
//! an app needs it, and not while something is held for a call that is still to come.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub struct Idle {
    state: Mutex<State>,
}

struct State {
    calls: usize,
    since: Instant,
    hold: Option<Instant>,
    pins: usize,
}

/// Held for as long as an app needs the helper.
pub struct Pin(Arc<Idle>);

/// Held for as long as a call runs.
pub struct Busy(Arc<Idle>);

impl Default for Idle {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                calls: 0,
                since: Instant::now(),
                hold: None,
                pins: 0,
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

    /// Until then there is something to stay for; `None` takes it back.
    pub fn hold(&self, until: Option<Instant>) {
        self.state().hold = until;
    }

    /// Keeps the helper for as long as the answer lives.
    pub fn pin(self: &Arc<Self>) -> Pin {
        self.state().pins += 1;
        Pin(self.clone())
    }

    /// Returns when no call has run for `idle` and nothing is pinned or held.
    pub async fn wait(&self, idle: Duration) {
        self.quiet(idle, true).await
    }

    /// Returns when no call has run for `idle` and nothing is pinned, whatever is held.
    pub async fn wait_for_calls(&self, idle: Duration) {
        self.quiet(idle, false).await
    }

    async fn quiet(&self, idle: Duration, held: bool) {
        // a hold can be shortened while we sleep, so never sleep long
        let step = idle.max(Duration::from_millis(10));
        loop {
            let left = {
                let state = self.state();
                if state.calls > 0 || state.pins > 0 {
                    step
                } else {
                    let hold = state.hold.filter(|_| held);
                    let hold = hold.map(|h| h.saturating_duration_since(Instant::now()));
                    let calls = idle.saturating_sub(state.since.elapsed());
                    calls.max(hold.unwrap_or_default()).min(step)
                }
            };
            if left.is_zero() {
                return;
            }
            tokio::time::sleep(left).await;
        }
    }
}

impl Drop for Pin {
    fn drop(&mut self) {
        self.0.state().pins -= 1;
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
    async fn every_pin_holds_and_a_text_given_up_does_not_free_it() {
        let idle = Arc::new(Idle::default());
        let short = Duration::from_millis(20);
        let (first, second) = (idle.pin(), idle.pin());
        idle.hold(None);
        assert!(timeout(short * 5, idle.wait(short)).await.is_err());
        assert!(timeout(short * 5, idle.wait_for_calls(short))
            .await
            .is_err());
        drop(first);
        assert!(timeout(short * 5, idle.wait(short)).await.is_err());
        drop(second);
        timeout(Duration::from_secs(2), idle.wait(short))
            .await
            .unwrap();
    }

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
