//! The page and its assets, compiled into the binary (`static/observatory/`). No CDNs, no
//! trackers: three.js is vendored under its MIT licence (`vendor/LICENSE-three.txt`).

pub struct Asset {
    pub name: &'static str,
    pub content_type: &'static str,
    pub bytes: &'static [u8],
}

const JS: &str = "text/javascript; charset=utf-8";
const JSON: &str = "application/json; charset=utf-8";

/// Served under `<base>/assets/<name>`.
pub static ASSETS: &[Asset] = &[
    Asset { name: "app.js", content_type: JS, bytes: include_bytes!("../../static/observatory/app.js") },
    Asset { name: "view.js", content_type: JS, bytes: include_bytes!("../../static/observatory/view.js") },
    Asset { name: "lib.js", content_type: JS, bytes: include_bytes!("../../static/observatory/lib.js") },
    Asset { name: "style.css", content_type: "text/css; charset=utf-8", bytes: include_bytes!("../../static/observatory/style.css") },
    Asset { name: "favicon.svg", content_type: "image/svg+xml", bytes: include_bytes!("../../static/observatory/favicon.svg") },
    // What SAGE says in the chat that isn't quoted from a book, and the questions it suggests
    // (edit these to change the wording).
    Asset { name: "about.json", content_type: JSON, bytes: include_bytes!("../../static/observatory/about.json") },
    Asset { name: "questions.json", content_type: JSON, bytes: include_bytes!("../../static/observatory/questions.json") },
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
        for want in ["app.js", "view.js", "lib.js", "three.module.min.js", "three.core.min.js", "OrbitControls.js", "snapshot"] {
            assert!(preloaded.contains(&want), "{want} is not preloaded: {links:?}");
        }
        let app = String::from_utf8_lossy(ASSETS.iter().find(|a| a.name == "app.js").unwrap().bytes);
        // The same URL, mode and credentials as the preload (an abort signal doesn't change the match).
        assert!(
            app.contains("fetch(g ? `${api('snapshot')}?g=${g}` : api('snapshot'), { signal: ctl.signal })"),
            "app.js's first snapshot fetch changed"
        );
    }

    #[test]
    fn the_page_has_a_status_pill_and_no_viewer_count() {
        let html = page("/live", "quoted");
        // The details open on demand from the pill, closed at first (nothing is remembered).
        let pill = html.split("<button class=\"pill\"").nth(1).and_then(|r| r.split('>').next()).expect("the pill");
        assert!(pill.contains("aria-expanded=\"false\"") && pill.contains("aria-controls=\"sheet\""), "{pill}");
        let sheet = html.split("id=\"sheet\"").nth(1).and_then(|r| r.split('>').next()).expect("the details");
        assert!(sheet.contains(" hidden"), "the details start closed: {sheet}");
        assert!(html.contains("id=\"sheet-x\""), "the details can be closed");
        for gone in ["<span>watching</span>", "stat-viewers", "panel-toggle"] {
            assert!(!html.contains(gone), "the page still has {gone}");
        }
        // The chat; a notice can take an answer's place, as one of SAGE's messages, its links built
        // by app.js (tel:, sms:, https: only).
        assert!(html.contains("id=\"thread\"") && html.contains("aria-live=\"polite\""));
        let app = String::from_utf8_lossy(ASSETS.iter().find(|a| a.name == "app.js").unwrap().bytes);
        assert!(app.contains("noticeNodes(j.notice)"), "a notice is shown as SAGE's reply");
        assert!(app.contains("safeHref(l.href)"), "notice links go through safeHref");
        assert!(!app.contains("innerHTML"), "server text goes in as text");
    }

    /// The page's pure helpers (`static/observatory/lib.js`: the next-book countdown, the
    /// notice's link filter, the constellation's tree and pull, the answer stream's buffer, the
    /// chat's small-talk matcher, replies and suggestions, checked against `about.json` and
    /// `questions.json` too) pass their unit tests (`tests/observatory_js/`), run with node when it is installed (18 or
    /// later; skipped otherwise).
    #[test]
    fn page_helpers_pass_their_node_tests() {
        use std::process::Command;
        let version = Command::new("node").arg("--version").output().ok().filter(|o| o.status.success());
        let major = version.as_ref().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().trim_start_matches('v').split('.').next()?.parse::<u32>().ok());
        if major.is_none_or(|m| m < 18) {
            eprintln!("node 18+ isn't installed: the page's JavaScript tests are skipped");
            return;
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        // The same layout, with a package.json saying the .js files are ES modules (older node
        // doesn't guess).
        let dir = tempfile::tempdir().unwrap();
        let tests = root.join("tests/observatory_js");
        std::fs::create_dir_all(dir.path().join("static/observatory")).unwrap();
        std::fs::create_dir_all(dir.path().join("tests/observatory_js")).unwrap();
        for name in ["lib.js", "about.json", "questions.json"] {
            std::fs::copy(root.join("static/observatory").join(name), dir.path().join("static/observatory").join(name)).unwrap();
        }
        let mut n = 0;
        for e in std::fs::read_dir(&tests).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "mjs") {
                std::fs::copy(&p, dir.path().join("tests/observatory_js").join(p.file_name().unwrap())).unwrap();
                n += 1;
            }
        }
        assert!(n > 0, "no tests in {}", tests.display());
        std::fs::write(dir.path().join("package.json"), "{\"type\": \"module\"}\n").unwrap();
        let out = Command::new("node").args(["--test", "tests/observatory_js/"]).current_dir(dir.path()).output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "node --test failed:\n{text}");
        assert!(text.contains("# fail 0") || text.contains("fail 0"), "{text}");
    }

    #[test]
    fn the_chat_texts_and_questions_are_json() {
        for name in ["about.json", "questions.json"] {
            let a = ASSETS.iter().find(|a| a.name == name).unwrap();
            let v: serde_json::Value = serde_json::from_slice(a.bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(v.is_object(), "{name}");
        }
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
