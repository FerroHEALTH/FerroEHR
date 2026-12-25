// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The paths of one COMPOSITION that need its template: its check against it
//! (`template`), its FLAT document read (`flat_to_rm`) and written
//! (`rm_to_flat`), and its STRUCTURED one read (`structured_to_rm`), each run
//! once for an instruction count under callgrind.
//!
//! A commit makes the check while the processor's cache holds other data, then
//! the COMPOSITION, as the RM pass before it leaves it. `template-in-commit`
//! runs the check once in that state, for a count of its cache misses, and
//! `template-time` prints its median time beside that of a check that follows
//! another one.

#![expect(clippy::print_stdout, reason = "the timings are this example's output")]

use std::error::Error;
use std::hint::black_box;
use std::time::{Duration, Instant};

use openehr_rm::v1_2::composition::composition::Composition;
use openehr_sdt::flat::convert::{rm_to_flat_text, rm_to_structured_text, submitted_rm_from_tree};
use openehr_sdt::flat::sim::flat::parse_flat_text;
use openehr_sdt::flat::sim::structured::parse_structured_text;
use openehr_sdt::flat::validation::validate_archetype_conformance_typed;
use openehr_sdt::flat::webtemplate::builder::build_web_template;
use openehr_sdt::rm_instance::validate_rm_and_terminology_typed;

/// The bytes written between two timed checks, above the last-level cache one
/// core of a CI machine reaches.
const OTHER_DATA: usize = 256 * 1024 * 1024;

/// The instant a document that states no time is read at.
const NOW: &str = "2026-01-01T00:00:00Z";

/// The checks timed in each state.
const ROUNDS: usize = 21;

/// Runs `path` and keeps its result opaque to the optimizer.
#[inline(never)]
fn measured<R>(path: impl FnOnce() -> R) -> R {
    black_box(path())
}

/// The median time of [`ROUNDS`] runs of `check`, each after `before`.
fn median(mut before: impl FnMut(), check: impl Fn()) -> Duration {
    let mut times: Vec<Duration> = (0..ROUNDS)
        .map(|_| {
            before();
            let started = Instant::now();
            check();
            started.elapsed()
        })
        .collect();
    times.sort_unstable();
    times.get(ROUNDS.div_euclid(2)).copied().unwrap_or_default()
}

/// Fills the processor's cache with `other`, then reads `composition` as the RM
/// pass of a commit does.
fn as_in_a_commit(other: &mut [u8], round: u8, composition: &Composition) {
    other.fill(round);
    black_box(&other);
    black_box(validate_rm_and_terminology_typed(composition));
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
    let first = validate_archetype_conformance_typed(&composition, &template);
    if !first.is_empty() {
        return Err(format!("the composition does not conform: {} findings", first.len()).into());
    }
    let check = || {
        measured(|| validate_archetype_conformance_typed(&composition, &template));
    };
    match path.as_str() {
        "template" => check(),
        "template-in-commit" => {
            as_in_a_commit(&mut vec![0; OTHER_DATA], 1, &composition);
            check();
        }
        "template-time" => {
            let again = median(|| (), check);
            let mut other = vec![0_u8; OTHER_DATA];
            let mut round = 0_u8;
            let in_a_commit = median(
                || {
                    round = round.wrapping_add(1);
                    as_in_a_commit(&mut other, round, &composition);
                },
                check,
            );
            println!(
                "template check, median of {ROUNDS}: {} us after another check, {} us as in a commit",
                again.as_micros(),
                in_a_commit.as_micros()
            );
        }
        "flat_to_rm" => {
            let flat = rm_to_flat_text(&composition, &template)?;
            measured(|| {
                parse_flat_text(flat.as_bytes())
                    .map(|tree| tree.and_then(|tree| submitted_rm_from_tree(&tree, &template, NOW)))
            })??;
        }
        "structured_to_rm" => {
            let structured = rm_to_structured_text(&composition, &template)?;
            measured(|| {
                parse_structured_text(structured.as_bytes())
                    .map(|tree| tree.and_then(|tree| submitted_rm_from_tree(&tree, &template, NOW)))
            })??;
        }
        "rm_to_flat" => {
            measured(|| rm_to_flat_text(&composition, &template))?;
        }
        other => return Err(format!("unknown path `{other}`").into()),
    }
    Ok(())
}
