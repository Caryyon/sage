//! The page and its assets, compiled into the binary (`static/observatory/`). No CDNs, no
//! trackers: three.js is vendored under its MIT licence (`vendor/LICENSE-three.txt`).

pub struct Asset {
    pub name: &'static str,
    pub content_type: &'static str,
    pub bytes: &'static [u8],
}

const JS: &str = "text/javascript; charset=utf-8";

/// Served under `<base>/assets/<name>`.
pub static ASSETS: &[Asset] = &[
    Asset { name: "app.js", content_type: JS, bytes: include_bytes!("../../static/observatory/app.js") },
    Asset { name: "view.js", content_type: JS, bytes: include_bytes!("../../static/observatory/view.js") },
    Asset { name: "style.css", content_type: "text/css; charset=utf-8", bytes: include_bytes!("../../static/observatory/style.css") },
    Asset { name: "favicon.svg", content_type: "image/svg+xml", bytes: include_bytes!("../../static/observatory/favicon.svg") },
    Asset { name: "three.module.min.js", content_type: JS, bytes: include_bytes!("../../static/observatory/vendor/three.module.min.js") },
    Asset { name: "three.core.min.js", content_type: JS, bytes: include_bytes!("../../static/observatory/vendor/three.core.min.js") },
    Asset { name: "OrbitControls.js", content_type: JS, bytes: include_bytes!("../../static/observatory/vendor/OrbitControls.js") },
    Asset {
        name: "LICENSE-three.txt",
        content_type: "text/plain; charset=utf-8",
        bytes: include_bytes!("../../static/observatory/vendor/LICENSE-three.txt"),
    },
];

const PAGE: &str = include_str!("../../static/observatory/index.html");

/// The page with `{{BASE}}` (the base path, already restricted to URL-safe characters by
/// [`super::normalise_base_path`]), `{{VERSION}}` and `{{ANSWERS}}` (`written` with `--llm on`,
/// else `quoted`: which texts the page shows) filled in.
pub fn page(base: &str, answers: &str) -> String {
    let answers = if answers == "written" { "written" } else { "quoted" };
    PAGE.replace("{{BASE}}", base).replace("{{VERSION}}", env!("CARGO_PKG_VERSION")).replace("{{ANSWERS}}", answers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_no_inline_script_or_style_and_no_third_party_urls() {
        let html = page("/live", "written");
        assert!(!html.contains("{{"), "every placeholder filled");
        let lower = html.to_ascii_lowercase();
        // Only external module scripts.
        for (i, _) in lower.match_indices("<script") {
            let tag = &lower[i..i + lower[i..].find('>').unwrap()];
            assert!(tag.contains("src="), "inline script: {tag}");
        }
        assert!(!lower.contains("<style"), "inline style element");
        assert!(!lower.contains(" style="), "inline style attribute");
        let handler = regex::Regex::new(r"\son[a-z]+\s*=").unwrap();
        assert!(!handler.is_match(&lower), "no inline event handlers");
        for a in ASSETS {
            let text = String::from_utf8_lossy(a.bytes);
            for host in ["cdn.", "googleapis", "unpkg", "jsdelivr", "analytics", "gtag"] {
                assert!(!text.contains(host), "{} mentions {host}", a.name);
            }
        }
        assert!(html.contains("/live/assets/app.js"));
    }

    #[test]
    fn the_page_preloads_its_modules_and_the_snapshot() {
        let html = page("/live", "written");
        let links: Vec<&str> = html.lines().map(str::trim).filter(|l| l.starts_with("<link") && l.contains("preload")).collect();
        let names: Vec<&str> = ASSETS.iter().map(|a| a.name).collect();
        let mut preloaded = Vec::new();
        for l in &links {
            let href = l.split("href=\"").nth(1).and_then(|r| r.split('"').next()).unwrap();
            if l.contains("rel=\"modulepreload\"") {
                let name = href.strip_prefix("/live/assets/").unwrap_or_else(|| panic!("{l}"));
                assert!(names.contains(&name), "{name} is preloaded but not served");
                preloaded.push(name);
            } else {
                // Must match app.js's first fetch exactly, or the browser fetches it twice.
                assert_eq!(*l, r#"<link rel="preload" href="/live/api/snapshot" as="fetch" crossorigin="anonymous">"#);
                preloaded.push("snapshot");
            }
        }
        for want in ["app.js", "view.js", "three.module.min.js", "three.core.min.js", "OrbitControls.js", "snapshot"] {
            assert!(preloaded.contains(&want), "{want} is not preloaded: {links:?}");
        }
        let app = String::from_utf8_lossy(ASSETS.iter().find(|a| a.name == "app.js").unwrap().bytes);
        assert!(app.contains("fetch(g ? `${api('snapshot')}?g=${g}` : api('snapshot'))"), "app.js's first snapshot fetch changed");
    }

    #[test]
    fn module_imports_resolve_to_served_assets() {
        let names: Vec<&str> = ASSETS.iter().map(|a| a.name).collect();
        for a in ASSETS.iter().filter(|a| a.name.ends_with(".js")) {
            let text = String::from_utf8_lossy(a.bytes);
            // Code only: skip comment lines (OrbitControls documents its upstream import).
            let code: String = text
                .lines()
                .filter(|l| {
                    let t = l.trim_start();
                    !(t.starts_with("//") || t.starts_with('*') || t.starts_with("/*"))
                })
                .collect::<Vec<_>>()
                .join("\n");
            for cap in code.split("from").skip(1) {
                let rest = cap.trim_start();
                let Some(q) = rest.chars().next().filter(|c| *c == '\'' || *c == '"') else { continue };
                let Some(end) = rest[1..].find(q) else { continue };
                let spec = &rest[1..1 + end];
                if let Some(file) = spec.strip_prefix("./") {
                    assert!(names.contains(&file), "{} imports {spec}, which isn't served", a.name);
                } else if spec.ends_with(".js") || spec == "three" {
                    panic!("{} imports bare or remote module {spec}", a.name);
                }
            }
        }
    }
}
