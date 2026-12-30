// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Shared corpus plumbing for the Simplified Formats and validation gates.

use std::fs;
use std::path::{Path, PathBuf};

/// Every `.json` under `tests/vendor/` and `tests/fixtures/twins/`, sorted; the
/// twins keep a refused vendored document's coverage.
pub(crate) fn corpus_files() -> Vec<PathBuf> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    let mut stack = vec![
        manifest.join("../openehr-its/tests/vendor"),
        manifest.join("../openehr-its/tests/fixtures/twins"),
    ];
    while let Some(dir) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "json") {
                    out.push(p);
                }
            }
        }
    }
    out.sort();
    out
}

/// The corpus-relative key of `path`, its corpus root stripped and separators
/// normalized.
pub(crate) fn corpus_rel(path: &Path) -> String {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let rel = [
        manifest.join("../openehr-its/tests/vendor"),
        manifest.join("tests/fixtures"),
    ]
    .iter()
    .find_map(|root| path.strip_prefix(root).ok())
    .unwrap_or(path);
    rel.display().to_string().replace('\\', "/")
}

/// The file a gate reads for the vendored fixture at `path`: its valid twin
/// when one exists, else `path`.
pub(crate) fn twinned(path: &Path) -> PathBuf {
    let Some(stem) = path.file_stem().and_then(std::ffi::OsStr::to_str) else {
        return path.to_path_buf();
    };
    let twin = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../openehr-its/tests/fixtures/twins")
        .join(format!("{stem}.valid.json"));
    if twin.is_file() {
        twin
    } else {
        path.to_path_buf()
    }
}

/// `record` with the content its template `wt` has no path for taken out, and
/// the RM paths of that content, as the refused read names them.
pub(crate) fn held_by(
    record: &serde_json::Value,
    wt: &openehr_sdt::flat::webtemplate::model::WebTemplate,
) -> (serde_json::Value, Vec<String>) {
    let mut held = record.clone();
    match openehr_sdt::flat::convert::composition_to_flat(record, wt) {
        Err(openehr_sdt::flat::error::FlatError::ContentWithoutPath { paths, .. }) => {
            // From the last to the first, so an index still names its member.
            for path in paths.iter().rev() {
                if take_out(&mut held, path).is_none() {
                    break;
                }
            }
            (held, paths)
        }
        _ => (held, Vec::new()),
    }
}

/// Takes what stands at `path` (`/content[1]/items[2]`, counted from 1) out of
/// `record`, and with it each object that loses a mandatory attribute; `None`
/// for a path the record does not have, so that the next read still refuses it.
fn take_out(record: &mut serde_json::Value, path: &str) -> Option<()> {
    let (owner, step) = path.rsplit_once('/')?;
    let host = owner
        .split('/')
        .skip(1)
        .try_fold(&mut *record, |node, step| match member(step) {
            Some((name, index)) => node.get_mut(name)?.get_mut(index),
            None => node.get_mut(step),
        })?
        .as_object_mut()?;
    let attribute = match member(step) {
        Some((name, index)) => {
            let members = host.get_mut(name)?.as_array_mut()?;
            if index >= members.len() {
                return None;
            }
            members.remove(index);
            if !members.is_empty() {
                return Some(());
            }
            name
        }
        None => step,
    };
    host.remove(attribute)?;
    let class = host.get("_type")?.as_str()?;
    if openehr_rm::v1_2::access::schema::attribute(class, attribute)?.mandatory {
        return take_out(record, owner);
    }
    Some(())
}

/// The attribute and the index from 0 of a step such as `items[2]`.
fn member(step: &str) -> Option<(&str, usize)> {
    let (name, index) = step.strip_suffix(']')?.split_once('[')?;
    Some((name, index.parse::<usize>().ok()?.checked_sub(1)?))
}

// ── Simplified-formats corpus pairing (flat.rs / structured.rs / webtemplate.rs) ──

/// The canonical-JSON composition corpus vendored in this crate.
pub(crate) fn composition_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../openehr-its/tests/vendor/openehr_sdk/composition/canonical_json")
}

/// The shared service fixture corpus (`corpus/fixtures/service`), resolved
/// from this crate's manifest directory.
pub(crate) fn service_corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/fixtures/service")
}

/// All directories that hold `.opt` operational templates for pairing.
pub(crate) fn opt_dirs() -> Vec<PathBuf> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    vec![
        manifest.join("../openehr-its/tests/fixtures/sdk"),
        manifest.join("tests/fixtures/better"),
        service_corpus_dir(),
    ]
}

/// Every `.opt` under `dir`, recursively, sorted for determinism.
pub(crate) fn opt_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(opt_files(&path));
        } else if path.extension().is_some_and(|e| e == "opt") {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// Build `templateId → WebTemplate` for every OPT the `opt14` parser can read.
pub(crate) fn web_templates()
-> std::collections::BTreeMap<String, openehr_sdt::flat::webtemplate::model::WebTemplate> {
    let mut out = std::collections::BTreeMap::new();
    for dir in opt_dirs() {
        for path in opt_files(&dir) {
            let Ok(xml) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(opt) = openehr_its::opt14::from_xml(&xml) else {
                continue;
            };
            if let Ok(wt) = openehr_sdt::flat::webtemplate::builder::build_web_template(&opt) {
                out.entry(wt.template_id.clone()).or_insert(wt);
            }
        }
    }
    out
}

/// Load every canonical COMPOSITION (with its file name + template id) from
/// the corpus, through the adjudicated-twin substitution.
pub(crate) fn compositions() -> Vec<(String, String, serde_json::Value)> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(composition_dir()) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(twinned(&path)) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if value.get("_type").and_then(serde_json::Value::as_str) != Some("COMPOSITION") {
            continue;
        }
        let Some(tid) = value
            .pointer("/archetype_details/template_id/value")
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        out.push((name, tid.to_owned(), value));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The first value of the RM type `rm_type` below `node`.
pub(crate) fn first<'a>(
    node: &'a mut serde_json::Value,
    rm_type: &str,
) -> Option<&'a mut serde_json::Value> {
    if node.get("_type").and_then(serde_json::Value::as_str) == Some(rm_type) {
        return Some(node);
    }
    match node {
        serde_json::Value::Object(members) => {
            members.values_mut().find_map(|held| first(held, rm_type))
        }
        serde_json::Value::Array(items) => items.iter_mut().find_map(|held| first(held, rm_type)),
        _ => None,
    }
}
