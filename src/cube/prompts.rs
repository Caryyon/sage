//! Amendment A9 (`docs/research/amendment-A9-llm-dream-v2.md` §A9.4, §A9.5): prompt sets as JSON
//! files, and the structured parsers of their replies. Research build only (`--features cube`).
//!
//! A prompt set (`eval/research2/a9-prompts/<id>.json`) gives, for each call kind (the dream's
//! generation and verification, LLMQ's follow-up query): a system message, a user template, few-shot
//! examples sent as earlier chat turns, a JSON schema sent as Ollama's `format`, `num_predict`, and
//! which schema fields carry the decision and the text. The file's sha256 is the set's identity:
//! it enters the dream's and the search's `params_hash`. Without a set, A7's prompts are used and
//! A7's request bytes are unchanged.
//!
//! The schema is kept as written (its key order is the order the model fills the fields in, and
//! `serde_json::Value` would sort it), minified, and sent unchanged. A reply is parsed as JSON
//! robustly (surrounding whitespace, a code fence or text around the object), then checked against
//! the schema: every `required` field present, string fields strings, `enum` fields one of their
//! values (compared trimmed and case-insensitively). Anything else is `unparsed`.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use super::infer::{norm, strip_quotes, FollowUp, Generated, Verdict, Q2_MAX_WORDS, STATEMENT_MAX_BYTES, STATEMENT_MAX_WORDS, STATEMENT_MIN_WORDS};
use super::llm::sha256_hex;

/// §A9.3: `num_predict` at most generation 256, verification 48, LLMQ 96.
pub const MAX_NUM_PREDICT_GEN: usize = 256;
pub const MAX_NUM_PREDICT_VERIFY: usize = 48;
pub const MAX_NUM_PREDICT_LLMQ: usize = 96;

/// The three call kinds of a prompt set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Generation,
    Verification,
    Llmq,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Generation => "generation",
            Kind::Verification => "verification",
            Kind::Llmq => "llmq",
        }
    }
    /// The user template's placeholders, in the order they must occur, each exactly once.
    pub fn placeholders(self) -> &'static [&'static str] {
        match self {
            Kind::Generation => &["A", "B"],
            Kind::Verification => &["A", "B", "statement"],
            Kind::Llmq => &["q", "sources"],
        }
    }
    fn max_num_predict(self) -> usize {
        match self {
            Kind::Generation => MAX_NUM_PREDICT_GEN,
            Kind::Verification => MAX_NUM_PREDICT_VERIFY,
            Kind::Llmq => MAX_NUM_PREDICT_LLMQ,
        }
    }
}

/// One call kind of a loaded set.
#[derive(Clone, Debug)]
pub struct CallKind {
    pub kind: Kind,
    pub system: String,
    /// The user template (`{A}`, `{B}`, `{statement}`, `{q}`, `{sources}` as [`Kind::placeholders`]).
    pub user: String,
    /// The examples as chat turns: the template filled with the example's values, and the
    /// example reply (minified, key order kept).
    pub turns: Vec<(String, String)>,
    /// The schema, minified with its key order kept: Ollama's `format`.
    pub schema: Box<RawValue>,
    /// The schema's properties in order, its `required` fields and each property's `enum` values.
    pub fields: Vec<String>,
    pub required: Vec<String>,
    pub enums: BTreeMap<String, Vec<String>>,
    pub num_predict: usize,
    /// Generation and verification: the decision field (`"yes"` / `"no"`).
    pub decision: Option<String>,
    /// Generation: the statement field. LLMQ: the query field.
    pub text: Option<String>,
}

/// A loaded prompt set.
#[derive(Clone, Debug)]
pub struct PromptSet {
    pub id: String,
    /// Lower-case hex sha256 of the file's bytes.
    pub sha256: String,
    pub path: String,
    pub generation: CallKind,
    pub verification: CallKind,
    pub llmq: CallKind,
}

#[derive(Debug)]
pub struct PromptSetError(pub String);

impl fmt::Display for PromptSetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for PromptSetError {}

fn err(s: impl Into<String>) -> PromptSetError {
    PromptSetError(s.into())
}

// ── The file ────────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileSet {
    id: String,
    /// Free text for the reader (what changed, from which set); part of the sha256, never sent.
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
    generation: Box<RawValue>,
    verification: Box<RawValue>,
    llmq: Box<RawValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileKind {
    system: String,
    user: String,
    #[serde(default)]
    examples: Vec<FileExample>,
    schema: Box<RawValue>,
    num_predict: usize,
    #[serde(default)]
    decision_field: Option<String>,
    #[serde(default)]
    text_field: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileExample {
    vars: BTreeMap<String, String>,
    reply: Box<RawValue>,
    /// Free text for the reader (what the example shows); never sent.
    #[serde(default)]
    #[allow(dead_code)]
    note: Option<String>,
}

/// A JSON object's keys in their written order (values ignored).
struct OrderedKeys(Vec<String>);

impl<'de> Deserialize<'de> for OrderedKeys {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OrderedKeys;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<OrderedKeys, A::Error> {
                let mut keys = vec![];
                while let Some(k) = m.next_key::<String>()? {
                    m.next_value::<IgnoredAny>()?;
                    keys.push(k);
                }
                Ok(OrderedKeys(keys))
            }
        }
        d.deserialize_map(V)
    }
}

#[derive(Deserialize)]
struct SchemaTop {
    #[serde(rename = "type")]
    ty: String,
    properties: OrderedKeys,
    #[serde(default)]
    required: Vec<String>,
}

/// JSON text with every whitespace outside strings removed; key order and string contents kept.
pub fn minify(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    let (mut in_str, mut esc) = (false, false);
    for c in json.chars() {
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c);
        }
    }
    out
}

fn minified(raw: &RawValue) -> Result<Box<RawValue>, PromptSetError> {
    RawValue::from_string(minify(raw.get())).map_err(|e| err(format!("invalid JSON: {e}")))
}

/// Fill `template`'s `{name}` placeholders in order, each exactly once, never rescanning inserted
/// text (as A7's `fill`).
pub fn fill(template: &str, values: &[(&str, &str)]) -> Result<String, String> {
    let mut out = String::with_capacity(template.len() + values.iter().map(|(_, v)| v.len()).sum::<usize>());
    let mut rest = template;
    for (name, v) in values {
        let ph = format!("{{{name}}}");
        let i = rest.find(&ph).ok_or_else(|| format!("the template lacks {ph} (or has it out of order)"))?;
        out.push_str(&rest[..i]);
        out.push_str(v);
        rest = &rest[i + ph.len()..];
    }
    out.push_str(rest);
    Ok(out)
}

impl CallKind {
    fn load(kind: Kind, raw: &RawValue) -> Result<CallKind, PromptSetError> {
        let k = kind.as_str();
        let f: FileKind = serde_json::from_str(raw.get()).map_err(|e| err(format!("{k}: {e}")))?;
        // The placeholders, in order, each exactly once.
        for name in kind.placeholders() {
            let n = f.user.matches(&format!("{{{name}}}")).count();
            if n != 1 {
                return Err(err(format!("{k}: the user template must hold {{{name}}} exactly once (it holds it {n} times)")));
            }
        }
        let probe: Vec<(&str, &str)> = kind.placeholders().iter().map(|p| (*p, "")).collect();
        fill(&f.user, &probe).map_err(|e| err(format!("{k}: {e}")))?;
        if f.num_predict == 0 || f.num_predict > kind.max_num_predict() {
            return Err(err(format!("{k}: num_predict must be 1..={} (§A9.3), not {}", kind.max_num_predict(), f.num_predict)));
        }
        // The schema: an object with properties; key order kept.
        let schema = minified(&f.schema).map_err(|e| err(format!("{k}: schema: {e}")))?;
        let top: SchemaTop = serde_json::from_str(schema.get()).map_err(|e| err(format!("{k}: schema: {e}")))?;
        if top.ty != "object" {
            return Err(err(format!("{k}: the schema's type must be \"object\"")));
        }
        let full: Value = serde_json::from_str(schema.get()).map_err(|e| err(format!("{k}: schema: {e}")))?;
        let mut enums = BTreeMap::new();
        for name in &top.properties.0 {
            let p = &full["properties"][name];
            if p["type"] != "string" {
                return Err(err(format!("{k}: schema property {name:?} must be of type string")));
            }
            if let Some(e) = p.get("enum") {
                let vals: Option<Vec<String>> = e.as_array().and_then(|a| a.iter().map(|x| x.as_str().map(str::to_string)).collect());
                enums.insert(name.clone(), vals.ok_or_else(|| err(format!("{k}: {name:?}'s enum must list strings")))?);
            }
        }
        for r in &top.required {
            if !top.properties.0.contains(r) {
                return Err(err(format!("{k}: required field {r:?} is not a property")));
            }
        }
        let fields = top.properties.0.clone();
        let pos = |name: &Option<String>| -> Result<Option<usize>, PromptSetError> {
            match name {
                None => Ok(None),
                Some(n) => fields.iter().position(|x| x == n).map(Some).ok_or_else(|| err(format!("{k}: field {n:?} is not in the schema"))),
            }
        };
        let (d, t) = (pos(&f.decision_field)?, pos(&f.text_field)?);
        match kind {
            Kind::Generation => {
                let (Some(d), Some(t)) = (d, t) else { return Err(err("generation: decision_field and text_field are required")) };
                // §A9.4: the two mentions first (extra fields only before the decision), then the
                // decision, then the statement as the last field.
                if d < 2 || t != d + 1 || t + 1 != fields.len() {
                    return Err(err("generation: the schema needs two mention fields before the decision, and the statement right after it, last"));
                }
            }
            Kind::Verification => {
                let Some(d) = d else { return Err(err("verification: decision_field is required")) };
                if d + 1 != fields.len() {
                    return Err(err("verification: the decision must be the schema's last field"));
                }
            }
            Kind::Llmq => {
                let Some(t) = t else { return Err(err("llmq: text_field is required")) };
                if t == 0 || t + 1 != fields.len() {
                    return Err(err("llmq: the entity field comes first and the query is the schema's last field"));
                }
            }
        }
        if let Some(d) = &f.decision_field {
            let ok = enums.get(d).is_some_and(|v| {
                let mut v: Vec<String> = v.iter().map(|x| x.to_lowercase()).collect();
                v.sort();
                v == ["no", "yes"]
            });
            if !ok {
                return Err(err(format!("{k}: the decision field {d:?} must have enum [\"yes\", \"no\"]")));
            }
        }
        for name in [&f.decision_field, &f.text_field].into_iter().flatten() {
            if !top.required.contains(name) {
                return Err(err(format!("{k}: {name:?} must be required")));
            }
        }
        let mut ck = CallKind {
            kind,
            system: f.system,
            user: f.user,
            turns: vec![],
            schema,
            fields,
            required: top.required,
            enums,
            num_predict: f.num_predict,
            decision: f.decision_field,
            text: f.text_field,
        };
        // The examples: each fills the template and has a reply that fits the schema.
        for (i, ex) in f.examples.iter().enumerate() {
            let names: Vec<&str> = ex.vars.keys().map(String::as_str).collect();
            let mut want: Vec<&str> = kind.placeholders().to_vec();
            want.sort_unstable();
            if names != want {
                return Err(err(format!("{k}: example {i} must give exactly {want:?}")));
            }
            let vals: Vec<(&str, &str)> = kind.placeholders().iter().map(|p| (*p, ex.vars[*p].as_str())).collect();
            let user = fill(&ck.user, &vals).map_err(|e| err(format!("{k}: example {i}: {e}")))?;
            let reply = minified(&ex.reply).map_err(|e| err(format!("{k}: example {i}: {e}")))?;
            if ck.fields_of(reply.get()).is_none() {
                return Err(err(format!("{k}: example {i}'s reply doesn't fit the schema")));
            }
            let keys: OrderedKeys = serde_json::from_str(reply.get()).map_err(|e| err(format!("{k}: example {i}: {e}")))?;
            let order: Vec<&String> = ck.fields.iter().filter(|f| keys.0.contains(f)).collect();
            if keys.0.iter().collect::<Vec<_>>() != order {
                return Err(err(format!("{k}: example {i}'s reply must give the fields in the schema's order")));
            }
            ck.turns.push((user, reply.get().to_string()));
        }
        Ok(ck)
    }

    /// The user message of a call.
    pub fn user_message(&self, values: &[(&str, &str)]) -> String {
        fill(&self.user, values).expect("the template was checked when the set was loaded")
    }

    /// The reply's fields, when it is a JSON object that fits the schema; `None` otherwise.
    /// Strings are trimmed; `enum` fields are lower-cased.
    pub fn fields_of(&self, reply: &str) -> Option<BTreeMap<String, String>> {
        let obj = json_object(reply)?;
        let mut out = BTreeMap::new();
        for name in &self.fields {
            match obj.get(name) {
                None => {
                    if self.required.contains(name) {
                        return None;
                    }
                }
                Some(Value::String(s)) => {
                    let s = s.trim();
                    let v = match self.enums.get(name) {
                        Some(allowed) => {
                            let low = s.to_lowercase();
                            if !allowed.iter().any(|a| a.to_lowercase() == low) {
                                return None;
                            }
                            low
                        }
                        None => s.to_string(),
                    };
                    out.insert(name.clone(), v);
                }
                Some(_) => return None,
            }
        }
        Some(out)
    }

    /// The characters of the system message and the examples (§A9.4 principle 7's budget).
    pub fn instruction_chars(&self) -> usize {
        self.system.chars().count() + self.turns.iter().map(|(u, a)| u.chars().count() + a.chars().count()).sum::<usize>()
    }
}

/// The first JSON object in `reply`: the whole reply, else inside a code fence, else the first
/// `{` that starts a complete object.
pub fn json_object(reply: &str) -> Option<Map<String, Value>> {
    let t = reply.trim();
    if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(t) {
        return Some(m);
    }
    for (i, _) in t.match_indices('{') {
        let mut it = serde_json::Deserializer::from_str(&t[i..]).into_iter::<Value>();
        if let Some(Ok(Value::Object(m))) = it.next() {
            return Some(m);
        }
    }
    None
}

impl PromptSet {
    /// Load and check a prompt-set file.
    pub fn load(path: &Path) -> Result<PromptSet, PromptSetError> {
        let bytes = std::fs::read(path).map_err(|e| err(format!("could not read the prompt set {}: {e}", path.display())))?;
        Self::from_bytes(&bytes, &path.display().to_string())
    }

    pub fn from_bytes(bytes: &[u8], path: &str) -> Result<PromptSet, PromptSetError> {
        let text = std::str::from_utf8(bytes).map_err(|e| err(format!("{path}: not UTF-8: {e}")))?;
        let f: FileSet = serde_json::from_str(text).map_err(|e| err(format!("{path}: {e}")))?;
        if f.id.trim().is_empty() {
            return Err(err(format!("{path}: the set needs an id")));
        }
        let with_path = |e: PromptSetError| err(format!("{path}: {e}"));
        Ok(PromptSet {
            id: f.id,
            sha256: sha256_hex(bytes),
            path: path.to_string(),
            generation: CallKind::load(Kind::Generation, &f.generation).map_err(with_path)?,
            verification: CallKind::load(Kind::Verification, &f.verification).map_err(with_path)?,
            llmq: CallKind::load(Kind::Llmq, &f.llmq).map_err(with_path)?,
        })
    }

    /// What the digest, `cube.llmq` and the logs record of the set.
    pub fn record(&self) -> Value {
        serde_json::json!({"id": self.id, "sha256": self.sha256, "path": self.path,
                           "num_predict": {"generation": self.generation.num_predict, "verification": self.verification.num_predict,
                                           "llmq": self.llmq.num_predict}})
    }

    /// What `params_hash` records of the set.
    pub fn params_string(&self) -> String {
        format!(
            "a9;prompt_set={};prompt_sha256={};np_gen={};np_verify={};np_llmq={};format=json_schema",
            self.id, self.sha256, self.generation.num_predict, self.verification.num_predict, self.llmq.num_predict
        )
    }
}

// ── The parsers (§A9.4) ─────────────────────────────────────────────────────────────────────

/// A generation reply: `"no"` → `none`; `"yes"` with an empty statement → `no_statement`; `"yes"`
/// with a statement → A7's C1 limits (4–60 words, at most 600 bytes, one pair of quotes
/// removed), else `unparsed`; a reply that isn't a JSON object fitting the schema → `unparsed`.
pub fn parse_generation(k: &CallKind, reply: &str) -> (Generated, Option<BTreeMap<String, String>>) {
    let Some(f) = k.fields_of(reply) else { return (Generated::Unparsed, None) };
    let (Some(d), Some(t)) = (k.decision.as_ref(), k.text.as_ref()) else { return (Generated::Unparsed, Some(f)) };
    let g = match f.get(d).map(String::as_str) {
        Some("no") => Generated::None,
        Some("yes") => {
            let s = strip_quotes(f.get(t).map(String::as_str).unwrap_or("").trim()).trim().to_string();
            let words = s.split_whitespace().count();
            if s.is_empty() {
                Generated::NoStatement
            } else if (STATEMENT_MIN_WORDS..=STATEMENT_MAX_WORDS).contains(&words) && s.len() <= STATEMENT_MAX_BYTES {
                Generated::Statement(s)
            } else {
                Generated::Unparsed
            }
        }
        _ => Generated::Unparsed,
    };
    (g, Some(f))
}

/// A verification reply: `"yes"` keeps, `"no"` rejects, anything unparsed is `verify_unparsed`.
pub fn parse_verification(k: &CallKind, reply: &str) -> (Verdict, Option<BTreeMap<String, String>>) {
    let Some(f) = k.fields_of(reply) else { return (Verdict::Unparsed, None) };
    let v = match k.decision.as_ref().and_then(|d| f.get(d)).map(String::as_str) {
        Some("yes") => Verdict::Yes,
        Some("no") => Verdict::No,
        _ => Verdict::Unparsed,
    };
    (v, Some(f))
}

/// An LLMQ reply: an empty query is `none`; a query must have 1 to 20 words and differ from `q`
/// after normalisation (A7's checks), else `unparsed`, as is a reply that doesn't fit the schema.
pub fn parse_follow_up(k: &CallKind, reply: &str, q: &str) -> (FollowUp, Option<BTreeMap<String, String>>) {
    let Some(f) = k.fields_of(reply) else { return (FollowUp::Unparsed, None) };
    let q2 = strip_quotes(k.text.as_ref().and_then(|t| f.get(t)).map(String::as_str).unwrap_or("").trim()).trim().to_string();
    let words = q2.split_whitespace().count();
    let out = if q2.is_empty() {
        FollowUp::None
    } else if (1..=Q2_MAX_WORDS).contains(&words) && norm(&q2) != norm(q) {
        FollowUp::Query(q2)
    } else {
        FollowUp::Unparsed
    };
    (out, Some(f))
}
