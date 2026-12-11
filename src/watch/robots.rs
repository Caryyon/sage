//! robots.txt (RFC 9309) for URL watches (WATCH_SPEC §4.2): the group for the product token
//! `sage` if there is one, else `*`; `Allow` / `Disallow` path prefixes with `*` and `$`; the
//! longest match wins, `Allow` on a tie.

use serde::{Deserialize, Serialize};

/// The product token SAGE's rules are looked up under.
const TOKEN: &str = "sage";

/// One rule of the group that applies to SAGE.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub allow: bool,
    pub pattern: String,
}

/// The rules that apply to SAGE (empty: everything allowed).
pub fn parse(text: &str) -> Vec<Rule> {
    #[derive(Default)]
    struct Group {
        agents: Vec<String>,
        rules: Vec<Rule>,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut in_agents = false;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        let Some((key, value)) = line.split_once(':') else { continue };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match key.as_str() {
            "user-agent" => {
                if !in_agents {
                    groups.push(Group::default());
                    in_agents = true;
                }
                if let Some(g) = groups.last_mut() {
                    g.agents.push(value.to_ascii_lowercase());
                }
            }
            "allow" | "disallow" => {
                in_agents = false;
                // An empty Disallow allows everything (it matches nothing).
                if value.is_empty() {
                    continue;
                }
                if let Some(g) = groups.last_mut() {
                    g.rules.push(Rule { allow: key == "allow", pattern: value.to_string() });
                }
            }
            _ => {}
        }
    }
    let ours = |a: &String| {
        let a = a.split('/').next().unwrap_or("").trim();
        a == TOKEN
    };
    let pick: Vec<&Group> = if groups.iter().any(|g| g.agents.iter().any(ours)) {
        groups.iter().filter(|g| g.agents.iter().any(ours)).collect()
    } else {
        groups.iter().filter(|g| g.agents.iter().any(|a| a == "*")).collect()
    };
    pick.into_iter().flat_map(|g| g.rules.iter().cloned()).collect()
}

/// May SAGE fetch `path` (path and query of the URL)?
pub fn allowed(rules: &[Rule], path: &str) -> bool {
    if path == "/robots.txt" {
        return true;
    }
    let mut best: Option<(usize, bool)> = None;
    for r in rules {
        if matches(&r.pattern, path) {
            let len = r.pattern.len();
            best = match best {
                Some((l, a)) if l > len || (l == len && a) => Some((l, a)),
                _ => Some((len, r.allow)),
            };
        }
    }
    best.is_none_or(|(_, allow)| allow)
}

/// Does `pattern` (a path prefix with `*` wildcards and an optional final `$`) match `path`?
fn matches(pattern: &str, path: &str) -> bool {
    let (pat, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let p = pat.as_bytes();
    let s = path.as_bytes();
    // reach[j]: the pattern read so far matches s[..j]. O(|p|·|s|): a hostile robots.txt
    // can't make this blow up the way backtracking over many `*` can.
    let mut reach = vec![false; s.len() + 1];
    reach[0] = true;
    for &c in p {
        let mut next = vec![false; s.len() + 1];
        if c == b'*' {
            let mut any = false;
            for j in 0..=s.len() {
                any |= reach[j];
                next[j] = any;
            }
        } else {
            for j in 0..s.len() {
                next[j + 1] = reach[j] && s[j] == c;
            }
        }
        reach = next;
        if !reach.iter().any(|&r| r) {
            return false;
        }
    }
    if anchored {
        reach[s.len()]
    } else {
        reach.iter().any(|&r| r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longest_match_and_groups() {
        let r = parse("User-agent: *\nDisallow: /private/\nAllow: /a/open/\nDisallow: /a/\n");
        assert!(!allowed(&r, "/private/p.html"));
        assert!(allowed(&r, "/public/p.html"));
        assert!(allowed(&r, "/a/open/p.html"));
        assert!(!allowed(&r, "/a/closed.html"));
        let r = parse("User-agent: *\nAllow: /\n\nUser-agent: SAGE\nDisallow: /docs/\n");
        assert!(!allowed(&r, "/docs/x.html"));
        assert!(allowed(&r, "/other.html"));
        let r = parse("User-agent: googlebot\nDisallow: /\n");
        assert!(allowed(&r, "/x"), "no group for sage or *: everything allowed");
        let r = parse("User-agent: a\nUser-agent: *\nDisallow: /x\n# c\nUser-agent: b\nDisallow: /y");
        assert!(!allowed(&r, "/x/1"));
        assert!(allowed(&r, "/y/1"));
    }

    #[test]
    fn wildcards_and_ties() {
        let r = parse("User-agent: *\nDisallow: /*.pdf$\nDisallow: /tmp*/x\n");
        assert!(!allowed(&r, "/docs/a.pdf"));
        assert!(allowed(&r, "/docs/a.pdf?x=1"));
        assert!(!allowed(&r, "/tmp123/x/y"));
        let r = parse("User-agent: *\nDisallow: /page\nAllow: /page\n");
        assert!(allowed(&r, "/page.html"), "Allow wins a tie");
        let r = parse("User-agent: *\nDisallow:\n");
        assert!(allowed(&r, "/anything"));
        assert!(allowed(&parse("User-agent: *\nDisallow: /\n"), "/robots.txt"));
    }
}
