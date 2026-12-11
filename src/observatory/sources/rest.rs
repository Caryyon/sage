//! reStructuredText into Markdown, lightly: enough for the Docs shelf to read Python's and
//! Django's documentation as prose. Section titles become headings (levels in the order their
//! underline styles first appear), literal blocks and code directives become fences, admonitions
//! and API descriptions keep their text (an API's signature in backticks), roles and links keep
//! their words, and everything else a directive or comment holds (toctrees, indexes, images,
//! includes, labels) is dropped.

/// Directives whose content is prose worth keeping.
const KEEP: &[&str] = &[
    "note",
    "warning",
    "tip",
    "important",
    "seealso",
    "hint",
    "caution",
    "attention",
    "danger",
    "admonition",
    "topic",
    "sidebar",
    "versionadded",
    "versionchanged",
    "deprecated",
    "deprecated-removed",
    "versionremoved",
    "glossary",
    "list-table",
    "rubric",
    "centered",
    "container",
    "impl-detail",
];
/// Directives that describe an API item: the argument is its signature.
const SIGNATURE: &[&str] = &[
    "function",
    "method",
    "class",
    "attribute",
    "data",
    "exception",
    "decorator",
    "decoratormethod",
    "classmethod",
    "staticmethod",
    "describe",
    "option",
    "cmdoption",
    "envvar",
    "opcode",
    "property",
    "type",
    "setting",
    "templatetag",
    "templatefilter",
    "django-admin",
    "django-admin-option",
    "fieldlookup",
    "coroutinefunction",
    "coroutinemethod",
    "abstractmethod",
    "awaitablefunction",
    "awaitablemethod",
];
/// Directives whose content is code.
const CODE: &[&str] = &[
    "code-block",
    "code",
    "sourcecode",
    "doctest",
    "testcode",
    "testoutput",
    "console",
    "parsed-literal",
];

fn indent_of(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

fn is_underline(l: &str) -> Option<char> {
    let t = l.trim_end();
    let c = t.chars().next()?;
    if t.len() >= 3
        && "=-~^\"'`#*+:._<>".contains(c)
        && t.chars().all(|x| x == c)
        && !l.starts_with(' ')
    {
        Some(c)
    } else {
        None
    }
}

/// The block indented deeper than `base` starting at line `i` (blank lines inside it kept),
/// dedented; and the index after it.
fn block(lines: &[&str], mut i: usize, base: usize) -> (Vec<String>, usize) {
    let mut out: Vec<&str> = Vec::new();
    while i < lines.len() {
        let l = lines[i];
        if l.trim().is_empty() || indent_of(l) > base {
            out.push(l);
            i += 1;
        } else {
            break;
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
        i -= 1;
    }
    let min = out
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| indent_of(l))
        .min()
        .unwrap_or(0);
    (
        out.iter()
            .map(|l| {
                if l.len() >= min {
                    l[min..].to_string()
                } else {
                    String::new()
                }
            })
            .collect(),
        i,
    )
}

/// Inline markup: roles, literals, links and emphasis to plain words (literals in backticks).
pub fn inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        // ``literal``
        if let Some(t) = rest.strip_prefix("``") {
            if let Some(e) = t.find("``") {
                out.push('`');
                out.push_str(&t[..e]);
                out.push('`');
                rest = &t[e + 2..];
                continue;
            }
        }
        // :role:`text` (and :domain:role:`text`)
        if rest.starts_with(':') {
            let name_len = rest[1..]
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == ':' || c == '-' || c == '_'))
                .map(|n| n + 1)
                .unwrap_or(rest.len());
            if name_len > 2 && rest[..name_len].ends_with(':') && rest[name_len..].starts_with('`')
            {
                let t = &rest[name_len + 1..];
                if let Some(e) = t.find('`') {
                    let mut text = &t[..e];
                    if let (Some(lt), true) = (text.rfind('<'), text.ends_with('>')) {
                        if lt > 0 {
                            text = text[..lt].trim_end();
                        }
                    }
                    let text = text.trim_start_matches(['~', '!']);
                    let role = &rest[1..name_len - 1];
                    let code = [
                        "func", "meth", "class", "mod", "attr", "data", "exc", "obj", "const",
                        "envvar", "option", "setting", "ttag", "tfilter", "lookup", "program",
                        "file", "samp", "keyword", "type", "c:func", "c:macro", "c:type", "c:data",
                        "py:func", "py:class", "py:meth", "py:mod",
                    ]
                    .iter()
                    .any(|r| role == *r || role.ends_with(&format!(":{r}")));
                    if code {
                        out.push('`');
                        out.push_str(text);
                        out.push('`');
                    } else {
                        out.push_str(text);
                    }
                    rest = t[e + 1..].trim_start_matches('_');
                    continue;
                }
            }
        }
        // `text <url>`_ and `text`_
        if let Some(t) = rest.strip_prefix('`') {
            if let Some(e) = t.find('`') {
                let mut text = &t[..e];
                if let (Some(lt), true) = (text.rfind('<'), text.ends_with('>')) {
                    if lt > 0 {
                        text = text[..lt].trim_end();
                    }
                }
                out.push_str(text);
                rest = t[e + 1..].trim_start_matches('_');
                continue;
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out.replace("**", "").replace("\\ ", "")
}

/// reST `text` as Markdown.
pub fn to_markdown(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\t', "    ");
    let lines: Vec<&str> = text.lines().collect();
    let mut styles: Vec<(char, bool)> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    let mut pending_literal = false;
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim();
        // A literal block after `::`.
        if pending_literal && !t.is_empty() {
            pending_literal = false;
            if indent_of(l) > 0 {
                let (b, next) = block(&lines, i, 0);
                out.push(format!("```\n{}\n```", b.join("\n")));
                i = next;
                continue;
            }
        }
        // Over- and underlined, or underlined, section titles.
        let over = is_underline(l).filter(|_| {
            i + 2 < lines.len()
                && is_underline(lines[i + 2]) == is_underline(l)
                && !lines[i + 1].trim().is_empty()
        });
        let under = (!t.is_empty()
            && i + 1 < lines.len()
            && indent_of(l) == 0
            && is_underline(l).is_none())
        .then(|| is_underline(lines[i + 1]))
        .flatten()
        .filter(|_| lines[i + 1].trim_end().chars().count() >= t.chars().count().min(3));
        if let Some((c, ov, title, skip)) = over
            .map(|c| (c, true, lines[i + 1].trim(), 3))
            .or(under.map(|c| (c, false, t, 2)))
        {
            let level = match styles.iter().position(|s| *s == (c, ov)) {
                Some(p) => p,
                None => {
                    styles.push((c, ov));
                    styles.len() - 1
                }
            };
            out.push(format!(
                "{} {}",
                "#".repeat((level + 1).min(6)),
                inline(title)
            ));
            i += skip;
            continue;
        }
        // Directives and comments.
        if let Some(d) = t.strip_prefix(".. ") {
            let base = indent_of(l);
            let (name, arg) = match d.split_once("::") {
                Some((n, a))
                    if !n.contains(' ')
                        && !n.starts_with('_')
                        && !n.starts_with('|')
                        && !n.starts_with('[') =>
                {
                    (n.trim().to_ascii_lowercase(), a.trim().to_string())
                }
                _ => (String::new(), String::new()),
            };
            let (mut b, next) = block(&lines, i + 1, base);
            i = next;
            if name.is_empty() {
                continue;
            }
            let local = name.rsplit(':').next().unwrap_or(&name).to_string();
            // Leading option lines (`:linenos:`).
            while b
                .first()
                .is_some_and(|x| x.starts_with(':') && x[1..].contains(':'))
            {
                b.remove(0);
            }
            if CODE.contains(&local.as_str()) {
                let lang = if local == "code-block" || local == "code" || local == "sourcecode" {
                    arg.split_whitespace().next().unwrap_or("")
                } else {
                    ""
                };
                let body = b.join("\n");
                if !body.trim().is_empty() {
                    out.push(format!("```{lang}\n{}\n```", body.trim_matches('\n')));
                }
            } else if SIGNATURE.contains(&local.as_str()) {
                if !arg.is_empty() {
                    out.push(format!("`{}`", arg.replace('`', "")));
                }
                out.push(to_markdown(&b.join("\n")));
            } else if KEEP.contains(&local.as_str()) {
                if !arg.is_empty()
                    && !local.starts_with("version")
                    && !local.starts_with("deprecated")
                {
                    out.push(inline(&arg));
                }
                out.push(to_markdown(&b.join("\n")));
            }
            continue;
        }
        if t.ends_with("::") {
            pending_literal = true;
            let s = t.trim_end_matches("::").trim_end();
            if !s.is_empty() {
                out.push(format!("{}{}:", " ".repeat(indent_of(l)), inline(s)));
            }
            i += 1;
            continue;
        }
        if t.starts_with("|") && t.contains("| replace::") {
            i += 1;
            continue;
        }
        out.push(if indent_of(l) > 0 && !t.starts_with(['-', '*', '+']) {
            inline(t)
        } else {
            inline(l)
        });
        i += 1;
    }
    let mut md = out.join("\n");
    while md.contains("\n\n\n") {
        md = md.replace("\n\n\n", "\n\n");
    }
    md.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_code_directives_and_roles() {
        let src = "\
:mod:`json` --- JSON encoder
============================

.. module:: json
   :synopsis: Encode and decode.

.. index:: single: JSON

Use :func:`json.dumps <json.dumps>` and ``loads``; see `the spec <https://json.org>`_.

Basic usage
-----------

Example::

    import json
    json.dumps([1])

.. function:: dumps(obj, *, indent=None)

   Serialize *obj* to a string.

   .. versionadded:: 3.1

.. note::
   Keys are strings.

.. code-block:: python
   :linenos:

   x = 1

.. toctree::
   :maxdepth: 1

   other
";
        let md = to_markdown(src);
        assert!(md.starts_with("# `json` --- JSON encoder"), "{md}");
        assert!(
            md.contains("Use `json.dumps` and `loads`; see the spec."),
            "{md}"
        );
        assert!(md.contains("## Basic usage"));
        assert!(
            md.contains("Example:\n\n```\nimport json\njson.dumps([1])\n```"),
            "{md}"
        );
        assert!(
            md.contains("`dumps(obj, *, indent=None)`\nSerialize *obj* to a string."),
            "{md}"
        );
        assert!(md.contains("Keys are strings."));
        assert!(md.contains("```python\nx = 1\n```"), "{md}");
        assert!(
            !md.contains("toctree")
                && !md.contains("maxdepth")
                && !md.contains("synopsis")
                && !md.contains("single: JSON")
                && !md.contains("other"),
            "{md}"
        );
    }
}
