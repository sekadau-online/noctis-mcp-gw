use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Rate limiter sliding-window (60 detik) per `agent_id` agar agen yang looping tidak membanjiri daemon.
#[derive(Clone)]
pub struct RateLimiter {
    max_per_min: usize,
    windows: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl RateLimiter {
    pub fn new(max_per_min: usize) -> Self {
        Self {
            max_per_min: max_per_min.max(1),
            windows: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Kembalikan `Ok(())` bila masih dalam kuota, atau `Err(retry_after_secs)` bila melebihi batas.
    pub fn check(&self, agent_id: &str) -> Result<(), u64> {
        let now = Instant::now();
        let window = Duration::from_secs(60);
        let mut map = self.windows.lock().map_err(|_| 1u64)?;
        let q = map.entry(agent_id.to_string()).or_default();
        while let Some(&front) = q.front() {
            if now.duration_since(front) >= window {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= self.max_per_min {
            let oldest = q.front().copied().unwrap_or(now);
            let wait = window.saturating_sub(now.duration_since(oldest)).as_secs().max(1);
            return Err(wait);
        }
        q.push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_per_agent_rate_limit_independently() {
        let rl = RateLimiter::new(2);
        assert!(rl.check("agent-a").is_ok());
        assert!(rl.check("agent-a").is_ok());
        assert!(rl.check("agent-a").is_err(), "panggilan ke-3 harus kena rate limit");
        assert!(rl.check("agent-b").is_ok(), "kuota agent-b harus terpisah");
    }
}
