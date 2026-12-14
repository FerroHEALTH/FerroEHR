// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Every assembled corpus archetype writes `translations` and
//! `description.details` as the ITS-JSON array of entries keyed by their own
//! `language` (ITS-JSON AM Release-2.2.0 `Aom2/AUTHORED_ARCHETYPE.json`, BASE
//! Release-1.1.0 `Resource/RESOURCE_DESCRIPTION.json`), and reads back equal.
//! An entry filed under a key other than its own language, which VRDLA
//! refuses at validation, reads back under its own language.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use openehr_adl::assemble::parse_artefact;
use openehr_adl::parse::Dialect;
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;

fn collect_adls(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_adls(&path, out);
        } else if path.extension().is_some_and(|e| e == "adls") {
            out.push(path);
        }
    }
}

/// The `language.code_string` of every entry of the array at `value`, or why
/// `value` is not the ITS-JSON keyed array.
fn keyed_languages(value: &serde_json::Value) -> Result<Vec<String>, String> {
    let entries = value.as_array().ok_or("not an array")?;
    entries
        .iter()
        .map(|e| {
            e.pointer("/language/code_string")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("an entry without language.code_string: {e}"))
        })
        .collect()
}

#[test]
fn corpus_archetypes_write_keyed_hashes_as_arrays_and_read_back_equal() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut files = Vec::new();
    collect_adls(&root, &mut files);
    files.sort();

    let mut translated = 0usize;
    let mut described = 0usize;
    let mut rekeyed = Vec::new();
    let mut failures = Vec::new();
    for path in &files {
        let src = std::fs::read_to_string(path).expect("read corpus file");
        let Ok(archetype) = parse_artefact(&src, Dialect::Adl2) else {
            continue;
        };
        let json = serde_json::to_value(&archetype).expect("write canonical JSON");
        for (pointer, count) in [
            ("/translations", &mut translated),
            ("/description/details", &mut described),
        ] {
            let Some(value) = json.pointer(pointer) else {
                continue;
            };
            match keyed_languages(value) {
                Ok(langs) if langs.iter().collect::<BTreeSet<_>>().len() == langs.len() => {
                    *count += 1;
                }
                Ok(langs) => failures.push(format!(
                    "{}{pointer}: repeated key in {langs:?}",
                    path.display()
                )),
                Err(why) => failures.push(format!("{}{pointer}: {why}", path.display())),
            }
        }
        match serde_json::from_value::<Archetype>(json.clone()) {
            Ok(back) if back == archetype => {}
            Ok(back) if serde_json::to_value(&back).ok().as_ref() == Some(&json) => {
                rekeyed.push(path.clone());
            }
            Ok(_) => failures.push(format!(
                "{}: read back a different archetype",
                path.display()
            )),
            Err(e) => failures.push(format!("{}: does not read back: {e}", path.display())),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let vrdla = "openEHR-EHR-OBSERVATION.VRDLA_inconsistent_lang_codes.v1.0.0.adls";
    assert!(
        rekeyed.len() == 1 && rekeyed.iter().all(|p| p.ends_with(vrdla)),
        "only the VRDLA fixture files an entry under another key: {rekeyed:?}"
    );
    assert!(translated > 0, "no corpus archetype carries translations");
    assert!(
        described > 0,
        "no corpus archetype carries description details"
    );
}
