// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(clippy::panic, reason = "test assertions/diagnostics/fixtures")]
//! The canonical JSON of every generated example COMPOSITION of the vendored
//! CKM templates, pinned byte for byte under `snapshots/examples/`, one file
//! per template and detail level, and the `type=output` form at `medium`
//! (#7574). The files are not named `.json`,
//! so the validation corpus walk does not read them as records.
//!
//! `write_the_example_fixtures` rewrites them for a deliberate change.

use std::path::{Path, PathBuf};

use openehr_its::opt14;
use openehr_sdt::flat::example::{DetailLevel, apply_output_uid, example_composition};
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::flat::webtemplate::model::WebTemplate;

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
            let Ok(example) = example_composition(&wt, level) else {
                continue;
            };
            out.push((
                format!("{stem}.{name}.golden"),
                openehr_its::json::to_canonical_json(&example),
            ));
        }
        if let Ok(mut example) = example_composition(&wt, DetailLevel::Medium) {
            apply_output_uid(&mut example, &wt.template_id);
            out.push((
                format!("{stem}.output.golden"),
                openehr_its::json::to_canonical_json(&example),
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

#[test]
#[ignore = "rewrites the example fixtures for a deliberate change"]
fn write_the_example_fixtures() {
    std::fs::create_dir_all(fixtures()).unwrap();
    for (file, text) in examples() {
        std::fs::write(fixtures().join(file), text).unwrap();
    }
}
