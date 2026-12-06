//! robots.txt, as RFC 9309 reads it: the group for our product token (`sage-observatory`) if
//! there is one, else the `*` group; the longest matching rule wins, Allow on a tie; `*` and
//! `$` in patterns. Crawl-delay is honoured too (at most a minute, [`super::Http::get_polite`]).

use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Robots {
    /// (allow, pattern)
    rules: Vec<(bool, String)>,
    pub crawl_delay: Duration,
}

impl Robots {
    /// The rules of `text` for a crawler whose User-Agent is `user_agent`.
    pub fn parse(text: &str, user_agent: &str) -> Robots {
        let token = user_agent
            .split('/')
            .next()
            .unwrap_or(user_agent)
            .trim()
            .to_ascii_lowercase();
        // Groups: (agents, rules, delay).
        let mut groups: Vec<(Vec<String>, Vec<(bool, String)>, Option<f64>)> = Vec::new();
        let mut in_agents = false;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "user-agent" => {
                    if !in_agents {
                        groups.push((Vec::new(), Vec::new(), None));
                    }
                    in_agents = true;
                    if let Some(g) = groups.last_mut() {
                        g.0.push(v.to_ascii_lowercase());
                    }
                }
                "allow" | "disallow" => {
                    in_agents = false;
                    if let Some(g) = groups.last_mut() {
                        if !v.is_empty() {
                            g.1.push((k == "allow", v.to_string()));
                        }
                    }
                }
                "crawl-delay" => {
                    in_agents = false;
                    if let Some(g) = groups.last_mut() {
                        g.2 = v.parse::<f64>().ok().filter(|d| d.is_finite() && *d >= 0.0);
                    }
                }
                _ => {}
            }
        }
        let mine: Vec<_> = groups
            .iter()
            .filter(|g| {
                g.0.iter()
                    .any(|a| a != "*" && !a.is_empty() && token.starts_with(a.as_str()))
            })
            .collect();
        let chosen = if mine.is_empty() {
            groups
                .iter()
                .filter(|g| g.0.iter().any(|a| a == "*"))
                .collect()
        } else {
            mine
        };
        let mut r = Robots::default();
        for g in chosen {
            r.rules.extend(g.1.iter().cloned());
            if let Some(d) = g.2 {
                r.crawl_delay = r.crawl_delay.max(Duration::from_secs_f64(d.min(60.0)));
            }
        }
        r
    }

    /// Whether `path` (with its query) may be fetched.
    pub fn allowed(&self, path: &str) -> bool {
        let mut best: Option<(usize, bool)> = None;
        for (allow, pat) in &self.rules {
            if matches(pat, path) {
                let len = pat.len();
                best = match best {
                    Some((l, a)) if l > len || (l == len && a) => Some((l, a)),
                    _ => Some((len, *allow)),
                };
            }
        }
        best.is_none_or(|(_, a)| a)
    }
}

/// Whether robots pattern `pat` (`*` any run, `$` the end) matches the start of `path`.
fn matches(pat: &str, path: &str) -> bool {
    let (pat, anchored) = match pat.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pat, false),
    };
    let parts: Vec<&str> = pat.split('*').collect();
    let mut pos = 0;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            if !path.starts_with(part) {
                return false;
            }
            pos = part.len();
            continue;
        }
        if part.is_empty() {
            continue;
        }
        if i == parts.len() - 1 && anchored {
            return path.len() >= pos + part.len() && path.ends_with(part);
        }
        match path[pos..].find(part) {
            Some(at) => pos += at + part.len(),
            None => return false,
        }
    }
    !anchored || pos == path.len() || pat.ends_with('*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_rules_and_patterns() {
        let txt = "User-agent: *\nDisallow: /private\nAllow: /private/ok\nDisallow: /*.pdf$\nCrawl-delay: 2\n\nUser-agent: OtherBot\nDisallow: /\n";
        let r = Robots::parse(txt, "SAGE-observatory/0.7 (+https://whatssage.ai/live)");
        assert!(r.allowed("/news/a"));
        assert!(!r.allowed("/private/x"));
        assert!(r.allowed("/private/ok/1"));
        assert!(!r.allowed("/files/a.pdf"));
        assert!(r.allowed("/files/a.pdf?x=1"));
        assert_eq!(r.crawl_delay, Duration::from_secs(2));
        let all = Robots::parse("User-agent: *\nDisallow: /\n", "SAGE-observatory/0.7");
        assert!(!all.allowed("/api/query"));
        let ours = Robots::parse(
            "User-agent: *\nDisallow: /\n\nUser-agent: sage-observatory\nAllow: /\n",
            "SAGE-observatory/0.7",
        );
        assert!(ours.allowed("/x"));
        assert!(Robots::parse("", "x").allowed("/anything"));
    }
}
