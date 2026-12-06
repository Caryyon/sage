//! Token buckets for `POST /api/search`: one per client, plus one for everybody together (a
//! backstop for when the per-client key can be forged, e.g. if the server is reached without
//! going through Cloudflare).

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use axum::http::HeaderMap;

/// Keys kept at most; past this, full (idle) buckets are dropped, then the oldest.
const MAX_KEYS: usize = 100_000;

#[derive(Clone, Copy, Debug)]
struct Bucket {
    tokens: f64,
    last: Instant,
}

/// A token bucket per key: `capacity` requests at once, refilled at `per_minute` per minute.
#[derive(Debug)]
pub struct RateLimiter {
    capacity: f64,
    per_sec: f64,
    buckets: HashMap<String, Bucket>,
}

impl RateLimiter {
    pub fn per_minute(per_minute: u32) -> Self {
        Self::new(per_minute.max(1) as f64, per_minute.max(1) as f64 / 60.0)
    }

    pub fn new(capacity: f64, per_sec: f64) -> Self {
        RateLimiter { capacity, per_sec, buckets: HashMap::new() }
    }

    /// Take a token for `key` at `now`; `Err(wait)` when there is none (try again after `wait`).
    pub fn check(&mut self, key: &str, now: Instant) -> Result<(), Duration> {
        if !self.buckets.contains_key(key) && self.buckets.len() >= MAX_KEYS {
            self.evict(now);
        }
        let (capacity, per_sec) = (self.capacity, self.per_sec);
        let b = self.buckets.entry(key.to_string()).or_insert(Bucket { tokens: capacity, last: now });
        let elapsed = now.saturating_duration_since(b.last).as_secs_f64();
        b.tokens = (b.tokens + elapsed * per_sec).min(capacity);
        b.last = now;
        if b.tokens >= 1.0 {
            b.tokens -= 1.0;
            Ok(())
        } else {
            let wait = (1.0 - b.tokens) / per_sec;
            Err(Duration::from_secs_f64(wait.max(0.001)))
        }
    }

    fn evict(&mut self, now: Instant) {
        let (capacity, per_sec) = (self.capacity, self.per_sec);
        self.buckets.retain(|_, b| b.tokens + now.saturating_duration_since(b.last).as_secs_f64() * per_sec < capacity);
        if self.buckets.len() >= MAX_KEYS {
            // Everyone is active: drop the longest-idle half.
            let mut lasts: Vec<Instant> = self.buckets.values().map(|b| b.last).collect();
            lasts.sort();
            let cut = lasts[lasts.len() / 2];
            self.buckets.retain(|_, b| b.last > cut);
        }
    }

    pub fn len(&self) -> usize {
        self.buckets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buckets.is_empty()
    }
}

/// Who is asking: the `CF-Connecting-IP` header when present and a valid address (the server
/// is meant to sit behind Cloudflare), else the TCP peer. IPv6 addresses count per /64 (one
/// subscriber's network), so rotating addresses inside it doesn't buy more requests.
pub fn client_key(headers: &HeaderMap, peer: SocketAddr) -> String {
    let ip = headers
        .get("cf-connecting-ip")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<IpAddr>().ok())
        .unwrap_or_else(|| peer.ip());
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_a_burst_then_refills_at_the_rate() {
        let mut rl = RateLimiter::per_minute(6);
        let t0 = Instant::now();
        for i in 0..6 {
            assert!(rl.check("a", t0).is_ok(), "request {i} of the burst");
        }
        let wait = rl.check("a", t0).unwrap_err();
        assert!(wait > Duration::from_secs(9) && wait <= Duration::from_secs(10), "{wait:?}");
        // Another client is unaffected.
        assert!(rl.check("b", t0).is_ok());
        // One token every 10 s.
        assert!(rl.check("a", t0 + Duration::from_secs(5)).is_err());
        assert!(rl.check("a", t0 + Duration::from_secs(11)).is_ok());
        assert!(rl.check("a", t0 + Duration::from_secs(12)).is_err());
        // Refill never exceeds the capacity.
        let later = t0 + Duration::from_secs(3600);
        for _ in 0..6 {
            assert!(rl.check("a", later).is_ok());
        }
        assert!(rl.check("a", later).is_err());
    }

    #[test]
    fn key_space_is_bounded() {
        let mut rl = RateLimiter::per_minute(6);
        let t0 = Instant::now();
        for i in 0..(MAX_KEYS + 10) {
            let _ = rl.check(&format!("k{i}"), t0 + Duration::from_secs(i as u64 / 1000));
        }
        assert!(rl.len() <= MAX_KEYS, "{}", rl.len());
    }

    #[test]
    fn client_key_prefers_a_valid_cf_header() {
        let peer: SocketAddr = "10.0.0.5:5555".parse().unwrap();
        let mut h = HeaderMap::new();
        assert_eq!(client_key(&h, peer), "10.0.0.5");
        h.insert("cf-connecting-ip", "203.0.113.9".parse().unwrap());
        assert_eq!(client_key(&h, peer), "203.0.113.9");
        h.insert("cf-connecting-ip", "not an ip; drop table".parse().unwrap());
        assert_eq!(client_key(&h, peer), "10.0.0.5", "garbage falls back to the peer");
        h.insert("cf-connecting-ip", "2001:db8:1:2:aaaa:bbbb:cccc:dddd".parse().unwrap());
        assert_eq!(client_key(&h, peer), "2001:db8:1:2::/64");
        h.insert("cf-connecting-ip", "2001:db8:1:2::9".parse().unwrap());
        assert_eq!(client_key(&h, peer), "2001:db8:1:2::/64", "same /64, same bucket");
        let v6peer: SocketAddr = "[::ffff:192.0.2.1]:80".parse().unwrap();
        assert_eq!(client_key(&HeaderMap::new(), v6peer), "192.0.2.1");
    }
}
