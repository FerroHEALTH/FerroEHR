// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! The canonical JSON of every generated example COMPOSITION of the vendored
//! CKM templates, pinned byte for byte under `snapshots/examples/`, one file
//! per template and detail level, and the `type=output` form at `medium`,
//! as the REST example operation writes them from the built tree (#7574). The files are not named `.json`,
//! so the validation corpus walk does not read them as records.
//!
//! `write_the_example_fixtures` rewrites them for a deliberate change.

use std::path::{Path, PathBuf};

use openehr_its::opt14;
use openehr_sdt::flat::example::{DetailLevel, example_composition_tree};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use serde_json::Value;

/// The three levels of `example_detail_level`.
const LEVELS: [(DetailLevel, &str); 3] = [
    (DetailLevel::Required, "required"),
    (DetailLevel::Medium, "medium"),
    (DetailLevel::Complete, "complete"),
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/it/snapshots/examples")
}

/// The COMPOSITION-rooted templates directly under the CKM corpus, sorted,
/// each with its web template.
fn templates() -> Vec<(String, WebTemplate)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/templates/ckm");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "opt"))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let name = path.display();
            let xml = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {name}: {e}"));
            let opt = opt14::from_xml(&xml).unwrap_or_else(|e| panic!("parse {name}: {e}"));
            let wt = build_web_template(&opt).unwrap_or_else(|e| panic!("build {name}: {e}"));
            let stem = path.file_stem()?.to_str()?.to_owned();
            (wt.tree.rm_type == "COMPOSITION").then_some((stem, wt))
        })
        .collect()
}

/// Every example as `(fixture file name, canonical JSON text)`, the text the
/// REST example operation serves.
fn examples() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (stem, wt) in templates() {
        for (level, name) in LEVELS {
            let Ok(example) = example_composition_tree(&wt, level) else {
                continue;
            };
            out.push((
                format!("{stem}.{name}.golden"),
                example.to_json().unwrap_or_else(|e| panic!("{stem}: {e}")),
            ));
        }
        if let Ok(mut example) = example_composition_tree(&wt, DetailLevel::Medium) {
            example
                .apply_output_uid(&wt.template_id)
                .unwrap_or_else(|e| panic!("{stem}: {e}"));
            out.push((
                format!("{stem}.output.golden"),
                example.to_json().unwrap_or_else(|e| panic!("{stem}: {e}")),
            ));
        }
    }
    out
}

#[test]
fn every_example_matches_its_fixture() {
    let examples = examples();
    assert!(examples.len() >= 30, "{} examples", examples.len());
    for (file, text) in examples {
        let path = fixtures().join(&file);
        let pinned = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        assert!(pinned == text, "{file} differs from its fixture");
    }
}

/// The parsed fixture `file`.
fn parsed(file: &str) -> Value {
    let path = fixtures().join(file);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {file}: {e}"))
}

/// The output form is the `medium` example plus its `uid`, member for
/// member: the typed tree places the `uid` in declaration order, where the
/// value path appended it last, and JSON object members carry no order
/// (RFC 8259 §4), which `Value`'s equality ignores.
#[test]
fn the_output_form_is_the_medium_example_with_its_uid() {
    let mut compared = 0;
    for (stem, _) in templates() {
        let output = format!("{stem}.output.golden");
        if !fixtures().join(&output).exists() {
            continue;
        }
        let mut expected = parsed(&format!("{stem}.medium.golden"));
        let output = parsed(&output);
        let Some(uid) = output.get("uid").cloned() else {
            panic!("{stem}: the output form carries no uid");
        };
        if let Value::Object(map) = &mut expected {
            map.insert("uid".to_owned(), uid);
        }
        assert_eq!(output, expected, "{stem}");
        compared += 1;
    }
    assert!(compared >= 10, "{compared} output forms compared");
}

#[test]
#[ignore = "rewrites the example fixtures for a deliberate change"]
fn write_the_example_fixtures() {
    std::fs::create_dir_all(fixtures()).unwrap();
    for (file, text) in examples() {
        std::fs::write(fixtures().join(file), text).unwrap();
    }
}
