//! Leases, idle unload and the model gate (PLAN 6.3, 6.4).
//! The time rules are pure functions of (state, now), so tests use a fake clock.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

#[derive(Debug)]
pub struct State {
    /// client -> lease end
    pub leases: HashMap<String, Instant>,
    /// model id -> requests running now
    pub active: HashMap<String, usize>,
    pub last_activity: Instant,
}

impl State {
    pub fn new(now: Instant) -> State {
        State {
            leases: HashMap::new(),
            active: HashMap::new(),
            last_activity: now,
        }
    }

    pub fn busy(&self) -> bool {
        self.active.values().any(|&n| n > 0)
    }

    /// The later of the last request end and the last lease end.
    fn quiet_since(&self) -> Instant {
        self.leases
            .values()
            .copied()
            .fold(self.last_activity, Instant::max)
    }

    fn quiet_for(&self, now: Instant, wait: Duration) -> bool {
        !self.busy() && now >= self.quiet_since() + wait
    }

    /// Unload when no request runs, no lease is alive, and `idle` has passed. `None` = never.
    pub fn unload_due(&self, now: Instant, idle: Option<Duration>) -> bool {
        idle.is_some_and(|d| self.quiet_for(now, d))
    }

    /// An engine started by the CLI exits after the idle time + 1 minute with no clients (PLAN 3).
    pub fn exit_due(&self, now: Instant, idle: Option<Duration>) -> bool {
        idle.is_some_and(|d| self.quiet_for(now, d + Duration::from_secs(60)))
    }

    pub fn lease(&mut self, client: &str, ttl: Duration, now: Instant) {
        self.leases.retain(|_, end| *end > now);
        self.leases.insert(client.to_string(), now + ttl);
    }

    pub fn live_leases(&self, now: Instant) -> usize {
        self.leases.values().filter(|end| **end > now).count()
    }

    /// The model that is generating now, other than `model`.
    pub fn other_active(&self, model: &str) -> Option<String> {
        self.active
            .iter()
            .find(|(m, n)| **n > 0 && m.as_str() != model)
            .map(|(m, _)| m.clone())
    }
}

/// Lets requests for one model run at the same time, but a request for another model waits
/// until the current answers end (no swap in the middle of an answer).
pub struct Gate {
    pub state: Mutex<State>,
    notify: Notify,
}

/// Held while a request runs (until the last byte of a streamed answer).
pub struct Ticket {
    gate: Arc<Gate>,
    model: String,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let mut s = self.gate.state.lock().unwrap();
        if let Some(n) = s.active.get_mut(&self.model) {
            *n = n.saturating_sub(1);
        }
        s.last_activity = Instant::now();
        drop(s);
        self.gate.notify.notify_waiters();
    }
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

impl Gate {
    pub fn new() -> Gate {
        Gate {
            state: Mutex::new(State::new(Instant::now())),
            notify: Notify::new(),
        }
    }

    /// Ok(ticket) if `model` may run now, else Err(the model that is generating).
    pub fn try_enter(self: &Arc<Self>, model: &str) -> Result<Ticket, String> {
        let mut s = self.state.lock().unwrap();
        if let Some(other) = s.other_active(model) {
            return Err(other);
        }
        *s.active.entry(model.to_string()).or_default() += 1;
        s.last_activity = Instant::now();
        Ok(Ticket {
            gate: self.clone(),
            model: model.to_string(),
        })
    }

    /// Waits until `model` may run. `on_wait(other)` is called about every `tick` while it waits.
    // shortcut: no fairness; a steady flow of requests for model A can keep B waiting. Add a queue if users see it.
    pub async fn enter(
        self: &Arc<Self>,
        model: &str,
        tick: Duration,
        mut on_wait: impl FnMut(&str),
    ) -> Ticket {
        loop {
            let notified = self.notify.notified();
            match self.try_enter(model) {
                Ok(t) => return t,
                Err(other) => on_wait(&other),
            }
            let _ = tokio::time::timeout(tick, notified).await;
        }
    }

    pub fn touch(&self) {
        self.state.lock().unwrap().last_activity = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn idle_unload_after_n_minutes_with_no_lease() {
        let t0 = Instant::now();
        let s = State::new(t0);
        assert!(!s.unload_due(t0 + 4 * MIN, Some(5 * MIN)));
        assert!(s.unload_due(t0 + 5 * MIN, Some(5 * MIN)));
    }

    #[test]
    fn never_means_never() {
        let t0 = Instant::now();
        let s = State::new(t0);
        assert!(!s.unload_due(t0 + 10_000 * MIN, None));
        assert!(!s.exit_due(t0 + 10_000 * MIN, None));
    }

    #[test]
    fn lease_keeps_model_loaded_until_it_ends() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        // The quick window renews a 60 s lease every 30 s for 20 minutes.
        for k in 0..40 {
            s.lease("quick", MIN, t0 + k * Duration::from_secs(30));
        }
        let last_end = t0 + 39 * Duration::from_secs(30) + MIN;
        assert!(!s.unload_due(t0 + 19 * MIN, Some(5 * MIN)));
        assert_eq!(s.live_leases(t0 + 19 * MIN), 1);
        assert!(!s.unload_due(last_end + 4 * MIN, Some(5 * MIN)));
        assert!(s.unload_due(last_end + 5 * MIN, Some(5 * MIN)));
        assert_eq!(s.live_leases(last_end), 0);
    }

    #[test]
    fn running_request_blocks_unload() {
        let t0 = Instant::now();
        let mut s = State::new(t0);
        s.active.insert("m".into(), 1);
        assert!(!s.unload_due(t0 + 60 * MIN, Some(5 * MIN)));
        s.active.insert("m".into(), 0);
        assert!(s.unload_due(t0 + 60 * MIN, Some(5 * MIN)));
    }

    #[test]
    fn cli_engine_exits_one_minute_after_idle() {
        let t0 = Instant::now();
        let s = State::new(t0);
        assert!(!s.exit_due(t0 + 5 * MIN, Some(5 * MIN)));
        assert!(s.exit_due(t0 + 6 * MIN, Some(5 * MIN)));
    }

    #[tokio::test]
    async fn gate_makes_other_model_wait_until_answer_ends() {
        let g = Arc::new(Gate::new());
        let a = g.try_enter("A").unwrap();
        let a2 = g.try_enter("A").unwrap(); // same model: runs at once
        assert_eq!(g.try_enter("B").err().as_deref(), Some("A"));
        drop(a);
        assert!(g.try_enter("B").is_err());
        let mut waited = 0;
        let enter_b = g.enter("B", Duration::from_millis(10), |_| waited += 1);
        let release = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(a2);
        };
        let (b, ()) = tokio::join!(enter_b, release);
        assert!(waited >= 1);
        assert_eq!(g.try_enter("A").err().as_deref(), Some("B"));
        drop(b);
    }
}
