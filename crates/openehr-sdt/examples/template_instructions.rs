// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Check one COMPOSITION against its template once, for an instruction count
//! under callgrind.

use std::error::Error;

use openehr_rm::v1_2::composition::composition::Composition;
use openehr_sdt::flat::validation::validate_archetype_conformance_typed;
use openehr_sdt::flat::webtemplate::builder::build_web_template;

/// Runs `path` and keeps its result opaque to the optimizer.
#[inline(never)]
fn measured<R>(path: impl FnOnce() -> R) -> R {
    std::hint::black_box(path())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(path), Some(input), Some(template)) = (args.next(), args.next(), args.next()) else {
        return Err("usage: template_instructions <path> <composition.json> <template.opt>".into());
    };
    let composition: Composition =
        openehr_its::json::from_canonical_json(&std::fs::read_to_string(input)?)?;
    let template = openehr_its::opt14::from_xml(&std::fs::read_to_string(template)?)?;
    let template = build_web_template(&template)?;
    // The template is compiled by its first check, as a server's first commit does.
    let first = validate_archetype_conformance_typed(&composition, &template);
    if !first.is_empty() {
        return Err(format!("the composition does not conform: {} findings", first.len()).into());
    }
    match path.as_str() {
        "template" => {
            measured(|| validate_archetype_conformance_typed(&composition, &template));
        }
        other => return Err(format!("unknown path `{other}`").into()),
    }
    Ok(())
}
