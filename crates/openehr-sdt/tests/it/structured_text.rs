// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! The STRUCTURED text parser against the document parser it replaces on the
//! commit path (#7295): over every STRUCTURED document the corpus yields and
//! the format's corner cases, [`parse_structured_text`] gives the tree, or the
//! refusal, the JSON value parse and the parser as it stood before gave.

use std::path::{Path, PathBuf};

use openehr_its::opt14;
use openehr_sdt::flat::convert::{composition_to_structured, flat_to_structured};
use openehr_sdt::flat::error::FlatError;
use openehr_sdt::flat::example::{DetailLevel, example_composition};
use openehr_sdt::flat::sim::SimDocument;
use openehr_sdt::flat::sim::structured::{parse_structured, parse_structured_text};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use serde_json::Value;

use crate::common::{compositions, opt_dirs, opt_files, web_templates};

/// The STRUCTURED document parser as it stood before the text parser
/// (`crates/openehr-sdt/src/flat/sim/structured.rs` at `d8a02456a6`), copied
/// whole as the oracle, with the rules decided since: a data value stands in an
/// array, and three suffixes keep an empty text.
mod oracle {
    use openehr_sdt::flat::error::FlatError;
    use openehr_sdt::flat::path::FlatKey;
    use openehr_sdt::flat::sim::{SimDocument, SimNode, is_present};
    use serde_json::Value;

    const CTX: &str = "ctx";

    pub(super) fn parse_structured(doc: &Value) -> Result<SimDocument, FlatError> {
        let Value::Object(map) = doc else {
            return Err(FlatError::Conversion(
                "a STRUCTURED document must be a JSON object".to_owned(),
            ));
        };
        let mut root = SimNode::default();
        for (key, value) in map {
            if !is_present(value) {
                continue;
            }
            if key == CTX {
                parse_ctx(value, root.occurrence_mut(CTX, None))?;
            } else {
                parse_child_property(&mut root, key, value, true)?;
            }
        }
        root.prune_empty();
        Ok(root)
    }

    fn parse_child_property(
        node: &mut SimNode,
        key: &str,
        value: &Value,
        is_root: bool,
    ) -> Result<(), FlatError> {
        if key.is_empty() {
            node.attrs.insert("".into(), value.clone());
            return Ok(());
        }
        if let Some(chain) = key.strip_prefix('|') {
            // Validate the suffix-chain syntax by parsing it as a key tail.
            FlatKey::parse(&format!("x|{chain}"))?;
            node.put_datum(chain.to_owned(), value.clone());
            return Ok(());
        }
        // A segment name, optionally `:i`-indexed (rule 2 allows indices to
        // remain in property names).
        let parsed = FlatKey::parse(key)?;
        let [segment] = parsed.segments.as_slice() else {
            return Err(FlatError::MalformedPath {
                path: key.to_owned(),
                reason: "a STRUCTURED property must be a single segment".to_owned(),
            });
        };
        if !parsed.suffixes.is_empty() {
            return Err(FlatError::MalformedPath {
                path: key.to_owned(),
                reason: "attribute suffixes inside a STRUCTURED node use \"|suffix\" properties"
                    .to_owned(),
            });
        }
        match value {
            Value::Array(items) => {
                let base = segment.index.unwrap_or(0);
                if items.len() > 1 || segment.index.is_some() {
                    node.children
                        .entry(segment.name.clone())
                        .or_default()
                        .indexed = true;
                }
                for (i, item) in items.iter().enumerate() {
                    if !is_present(item) {
                        continue;
                    }
                    let occ = node.place_mut(
                        &segment.name,
                        base.saturating_add(u32::try_from(i).unwrap_or(u32::MAX)),
                    );
                    parse_occurrence(occ, item)?;
                }
            }
            other if is_root => {
                let occ = node.occurrence_mut(&segment.name, segment.index);
                parse_occurrence(occ, other)?;
            }
            _ => {
                return Err(FlatError::MalformedPath {
                    path: key.to_owned(),
                    reason: "a STRUCTURED data value stands in an array, even when it is the only \
                             one (master04 §Structured format, rule 5)"
                        .to_owned(),
                });
            }
        }
        Ok(())
    }

    /// Whether `val` is the empty unit of a dimensionless quantity (RM
    /// `master06-quantity_package.adoc` §`DV_QUANTITY`) or the empty `system_id` a
    /// stored feeder audit holds.
    fn keeps_empty(key: &str, val: &Value) -> bool {
        matches!(key, "|units" | "|unit" | "|system_id") && val.as_str() == Some("")
    }

    /// One occurrence value: a scalar (bare-only leaf) or a nested object.
    fn parse_occurrence(occ: &mut SimNode, value: &Value) -> Result<(), FlatError> {
        match value {
            Value::Object(map) => {
                for (key, val) in map {
                    if !is_present(val) && !keeps_empty(key, val) {
                        continue;
                    }
                    parse_child_property(occ, key, val, false)?;
                }
                Ok(())
            }
            scalar => {
                occ.attrs.insert("".into(), scalar.clone());
                Ok(())
            }
        }
    }

    fn parse_ctx(value: &Value, ctx: &mut SimNode) -> Result<(), FlatError> {
        let Value::Object(map) = value else {
            return Err(FlatError::Conversion(
                "the STRUCTURED ctx property must be a JSON object".to_owned(),
            ));
        };
        for (key, val) in map {
            if !is_present(val) {
                continue;
            }
            let parsed = FlatKey::parse(key)?;
            let [segment] = parsed.segments.as_slice() else {
                return Err(FlatError::MalformedPath {
                    path: format!("ctx/{key}"),
                    reason: "a ctx property must be a single key".to_owned(),
                });
            };
            match val {
                Value::Array(items) => {
                    ctx.children
                        .entry(segment.name.clone())
                        .or_default()
                        .indexed = true;
                    for (i, item) in items.iter().enumerate() {
                        if !is_present(item) {
                            continue;
                        }
                        let occ =
                            ctx.place_mut(&segment.name, u32::try_from(i).unwrap_or(u32::MAX));
                        parse_ctx_item(occ, item, key)?;
                    }
                }
                other => {
                    let occ = ctx.occurrence_mut(&segment.name, segment.index);
                    parse_ctx_item(occ, other, key)?;
                }
            }
        }
        Ok(())
    }

    fn parse_ctx_item(occ: &mut SimNode, value: &Value, key: &str) -> Result<(), FlatError> {
        match value {
            Value::Object(map) => {
                for (prop, val) in map {
                    if !is_present(val) {
                        continue;
                    }
                    let Some(chain) = prop.strip_prefix('|') else {
                        return Err(FlatError::MalformedPath {
                            path: format!("ctx/{key}"),
                            reason: format!(
                                "ctx object properties must be \"|suffix\" parts, got {prop:?}"
                            ),
                        });
                    };
                    occ.put_datum(chain.to_owned(), val.clone());
                }
                Ok(())
            }
            scalar => {
                occ.attrs.insert("".into(), scalar.clone());
                Ok(())
            }
        }
    }
}

/// What a parse of STRUCTURED text came to, comparable across the parsers:
/// the tree, the STRUCTURED refusal as it reads, or text that is no JSON.
#[derive(Debug, PartialEq)]
enum Outcome {
    Tree(SimDocument),
    Refused(String),
    NoJson,
}

impl From<Result<SimDocument, FlatError>> for Outcome {
    fn from(parsed: Result<SimDocument, FlatError>) -> Self {
        parsed.map_or_else(|e| Self::Refused(e.to_string()), Self::Tree)
    }
}

/// Holds the three parses of `text` equal: the text parser, the document
/// parser over the JSON value, and the oracle over the same value.
fn agree(text: &[u8], label: &str) {
    let document: Result<Value, _> = serde_json::from_slice(text);
    let before = document
        .as_ref()
        .map_or(Outcome::NoJson, |doc| oracle::parse_structured(doc).into());
    let now = document
        .as_ref()
        .map_or(Outcome::NoJson, |doc| parse_structured(doc).into());
    let streamed = parse_structured_text(text).map_or(Outcome::NoJson, Outcome::from);
    assert_eq!(
        streamed, before,
        "{label}: the text parse against the oracle"
    );
    assert_eq!(
        now, before,
        "{label}: the document parse against the oracle"
    );
}

/// [`agree`] over `doc` written compact and written with indentation.
fn agree_written(doc: &Value, label: &str) {
    agree(
        &serde_json::to_vec(doc).unwrap_or_else(|e| panic!("{label}: {e}")),
        label,
    );
    agree(
        &serde_json::to_vec_pretty(doc).unwrap_or_else(|e| panic!("{label}: {e}")),
        &format!("{label} (indented)"),
    );
}

/// Every vendored canonical COMPOSITION whose template the corpus holds,
/// written as STRUCTURED.
#[test]
fn the_composition_corpus_parses_alike() {
    let templates = web_templates();
    let mut seen = 0;
    for (name, template_id, composition) in compositions() {
        let Some(wt) = templates.get(&template_id) else {
            continue;
        };
        let Ok(structured) = composition_to_structured(&composition, wt) else {
            continue;
        };
        agree_written(&structured, &name);
        seen += 1;
    }
    assert!(seen >= 10, "expected the composition corpus, parsed {seen}");
}

/// The Simplified Formats fixtures: each STRUCTURED one as it is stored, and
/// each FLAT one turned into STRUCTURED by the template-free transform.
#[test]
fn the_simplified_formats_fixtures_parse_alike() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/fixtures/sf");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    let mut seen = 0;
    for path in files {
        let name = path.display().to_string();
        let text = std::fs::read(&path).unwrap_or_else(|e| panic!("read {name}: {e}"));
        let file = path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or("");
        if file.starts_with("structured.") {
            agree(&text, &name);
            seen += 1;
        } else if file.starts_with("flat.") {
            let Ok(Value::Object(flat)) = serde_json::from_slice::<Value>(&text) else {
                continue;
            };
            if let Ok(structured) = flat_to_structured(&flat) {
                agree_written(&structured, &name);
                seen += 1;
            }
        }
    }
    assert!(seen >= 20, "expected the fixtures, parsed {seen}");
}

/// The `required` and `medium` examples of every template the corpus holds,
/// the full CKM library and the openehr-sdk-go templates included, written as
/// STRUCTURED.
#[test]
fn the_generated_examples_parse_alike() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files: Vec<PathBuf> = Vec::new();
    for dir in opt_dirs().into_iter().chain([
        manifest.join("../../corpus/templates/ckm"),
        manifest.join("../../corpus/templates/openehr-sdk-go/testkit/corpus/templates"),
    ]) {
        files.extend(opt_files(&dir));
    }
    let mut seen = 0;
    for path in files {
        let name = path.display().to_string();
        let Ok(xml) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(opt) = opt14::from_xml(&xml) else {
            continue;
        };
        let Ok(wt) = build_web_template(&opt) else {
            continue;
        };
        if wt.tree.rm_type != "COMPOSITION" {
            continue;
        }
        for level in [DetailLevel::Required, DetailLevel::Medium] {
            let Ok(example) = example_composition(&wt, level) else {
                continue;
            };
            let Ok(structured) = composition_to_structured(&example, &wt) else {
                continue;
            };
            let label = format!("{name}@{level:?}");
            let text = serde_json::to_vec(&structured).unwrap_or_else(|e| panic!("{label}: {e}"));
            agree(&text, &label);
            seen += 1;
        }
    }
    assert!(seen >= 300, "expected the template corpus, parsed {seen}");
}

/// The format's corner cases, each as its text: presence, index holes,
/// explicit indices, a single occurrence without its array, the `ctx` forms,
/// `|raw` parts, repeated keys, escaped keys, whitespace and every refusal.
const CORNER_CASES: &[(&str, &str)] = &[
    ("an empty document", "{}"),
    (
        "absent values",
        r#"{"a": null, "b": "", "c": [], "d": {}, "ctx": {}}"#,
    ),
    (
        "an object of absent values",
        r#"{"a": {"x": null, "y": "", "z": [], "w": {}}}"#,
    ),
    (
        "array holes",
        r#"{"a": {"b": [null, {}, "", [], {"c": [1]}, {"c": null}]}}"#,
    ),
    ("a hole-only array", r#"{"a": {"b": [null, null]}}"#),
    ("one absent element", r#"{"a": {"b": [null]}}"#),
    ("an indexed absent element", r#"{"a": {"b:3": [null]}}"#),
    (
        "an explicit index",
        r#"{"a": {"b:2": [{"c": [1]}, {"c": [2]}]}}"#,
    ),
    ("an indexed single object", r#"{"a": {"b:1": {"c": [1]}}}"#),
    (
        "an unwrapped occurrence",
        r#"{"a": {"b": {"c": [{"": "x", "|code": "y"}]}}}"#,
    ),
    ("an unwrapped scalar", r#"{"a": {"b": "x"}}"#),
    (
        "a repeated index",
        r#"{"a": {"b:0": [{"c": [1]}], "b": [{"d": [2]}]}}"#,
    ),
    (
        "nested arrays as a value",
        r#"{"a": {"b": [[1, 2], [[]], {"c": [[3]]}]}}"#,
    ),
    (
        "an object datum",
        r#"{"a": {"b": [{"|value": {"x": [1, {"y": null}]}}]}}"#,
    ),
    (
        "a raw part",
        r#"{"a": {"b": [{"|raw": {"_type": "DV_TEXT", "value": "v"}}]}}"#,
    ),
    (
        "an absent raw part",
        r#"{"a": {"b": [{"|raw": {}, "|raw:0": null, "": 1}]}}"#,
    ),
    (
        "a raw part with whitespace",
        "{\"a\": {\"b\": [{\"|raw\" :\n { \"_type\" : \"DV_TEXT\" ,\"value\":\"v\" } }]}}",
    ),
    (
        "a chained suffix",
        r#"{"a": {"b": [{"|_link:0|meaning|code": "c"}]}}"#,
    ),
    (
        "numbers",
        r#"{"a": {"b": [{"|magnitude": 1.0, "|precision": -0, "|x": 1e400, "|y": 18446744073709551616, "|z": 0.1}]}}"#,
    ),
    (
        "escaped keys and values",
        r#"{"a\u0062": {"\u007cunit": "\u00b0C", "c\"d": [{"": "\n"}]}}"#,
    ),
    (
        "repeated keys",
        r#"{"a": {"b": [{"c": [1]}], "b": [{"d": [2]}]}, "a": {"e": [3]}}"#,
    ),
    (
        "a repeated key at depth",
        r#"{"a": {"b": [{"c": [1], "c": null, "d": [2]}]}}"#,
    ),
    (
        "a repeating data root",
        r#"{"a": [{"b": [1]}, {"b": [2]}]}"#,
    ),
    (
        "ctx scalars",
        r#"{"ctx": {"language": "en", "territory": "US", "composer_name": ""}}"#,
    ),
    (
        "ctx arrays",
        r#"{"ctx": {"participation_name": ["A", null, "", "B"], "id_scheme": []}}"#,
    ),
    (
        "ctx objects",
        r#"{"ctx": {"work_flow_id": {"|id": "567", "|type": "ORG", "|x": null}}}"#,
    ),
    (
        "ctx indexed key",
        r#"{"ctx": {"participation_name:2": "C"}}"#,
    ),
    (
        "ctx raw",
        r#"{"ctx": {"health_care_facility": {"|raw": {"_type": "PARTY_IDENTIFIED"}}}}"#,
    ),
    (
        "ctx array of objects",
        r#"{"ctx": {"participation_id": [{"|id": "1"}, {}, {"|id": "2"}]}}"#,
    ),
    ("ctx nested arrays", r#"{"ctx": {"a": [[1], [{"|b": 2}]]}}"#),
    (
        "ctx repeated keys",
        r#"{"ctx": {"language": "en", "language": "de"}}"#,
    ),
    (
        "whitespace",
        " \n { \"a\" : { \"b\" : [ { \"c\" : [ 1 ] } , { } ] } } \t ",
    ),
    ("a document that is an array", "[1, 2]"),
    ("a document that is a string", r#""x""#),
    ("a document that is null", "null"),
    ("a ctx that is no object", r#"{"ctx": "en"}"#),
    ("a ctx array of scalars", r#"{"ctx": ["en"]}"#),
    (
        "a ctx property that is no suffix",
        r#"{"ctx": {"language": {"code": "en"}}}"#,
    ),
    ("a ctx key of two segments", r#"{"ctx": {"a/b": "x"}}"#),
    ("a malformed ctx key", r#"{"ctx": {"a:x": "x"}}"#),
    ("a property of two segments", r#"{"a": {"b/c": [1]}}"#),
    ("a property with a suffix", r#"{"a": {"b|c": [1]}}"#),
    ("a malformed index", r#"{"a": {"b:x": [1]}}"#),
    ("an empty suffix", r#"{"a": {"b": [{"|": 1}]}}"#),
    ("a malformed suffix chain", r#"{"a": {"b": [{"|c:x": 1}]}}"#),
    (
        "an absent malformed key",
        r#"{"a": {"b/c": null, "d|e": [], "|": {}}}"#,
    ),
    (
        "the first of two refusals",
        r#"{"a": {"b/c": [1]}, "ctx": "x"}"#,
    ),
    ("a refusal beside bad JSON", r#"{"a": {"b/c": [1]}, "#),
    ("bad JSON", r#"{"a": [1, }"#),
    (
        "a raw part holding a number out of range",
        r#"{"a": {"b": [{"|raw": {"magnitude": 1e400}}]}}"#,
    ),
    (
        "a raw property inside a datum",
        r#"{"a": {"b": [{"|value": {"|raw": {"y": [1, null]}, "a": "z"}}]}}"#,
    ),
    (
        "keys out of order, one of them three times",
        r#"{"z": [1], "b": {"y": [1], "c": [2], "y": [3], "a": [4], "y": [5]}, "a": [6]}"#,
    ),
    ("trailing text", r#"{"a": 1} x"#),
    ("an empty text", ""),
];

/// Every one of [`CORNER_CASES`].
#[test]
fn the_corner_cases_parse_alike() {
    for (label, text) in CORNER_CASES {
        agree(text.as_bytes(), label);
    }
}

/// An object of many properties, one of its first keys repeated among the
/// last and one of the last repeated beside it.
#[test]
fn a_large_object_with_repeated_keys_parses_alike() {
    let mut properties: Vec<String> = (0..80).rev().map(|n| format!(r#""k{n}": [{n}]"#)).collect();
    properties.push(r#""k79": ["the first again"]"#.to_owned());
    properties.push(r#""k1": ["a late one again"]"#.to_owned());
    let text = format!(r#"{{"a": {{{}}}}}"#, properties.join(", "));
    agree(text.as_bytes(), "a large object");
}
