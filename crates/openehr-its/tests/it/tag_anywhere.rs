// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-FileCopyrightText: openEHR Foundation
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A canonical document reads to the same value whatever the order of its
//! members, `_type` included (JSON object members are unordered, RFC 8259
//! §4), and the members read ahead of `_type` cost no JSON tree: decoding the
//! IPS composition in `jsonb`'s member order or with `_type` last in every
//! object stays under a bound (#7639). No openEHR spec governs how a reader
//! is implemented: our own design.

use openehr_its::json::from_canonical_json;
use openehr_rm::v1_2::composition::composition::Composition;
use proptest::prelude::{ProptestConfig, any, prop_assert_eq, proptest};
use serde_json::Value;

/// The IPS composition of the openEHR SDK corpus, in canonical order.
const IPS: &str =
    include_str!("../vendor/openehr_sdk/composition/canonical_json/ips_canonical.json");

/// The most allocations decoding the IPS composition in `jsonb`'s member
/// order may make beyond decoding it in canonical order: 3,850 measured,
/// 7,229 while the members ahead of `_type` were read into a JSON tree.
const JSONB_OVER_CANONICAL: u64 = 3_900;

/// The most allocations decoding the IPS composition with `_type` last in
/// every object may make: 22,948 measured, 33,065 while the members ahead of
/// `_type` were read into a JSON tree.
const TYPE_LAST: u64 = 23_000;

/// Puts an object's members in an order, varied between objects by a seed.
type Order = fn(&mut Vec<(&String, &Value)>, u64);

/// Writes `value` as JSON, each object's members put in order by `order`.
fn written(value: &Value, order: Order, seed: u64, out: &mut String) {
    match value {
        Value::Object(members) => {
            let mut entries: Vec<(&String, &Value)> = members.iter().collect();
            order(&mut entries, seed);
            out.push('{');
            for (position, (name, member)) in entries.into_iter().enumerate() {
                if position > 0 {
                    out.push(',');
                }
                out.push_str(&Value::from(name.as_str()).to_string());
                out.push(':');
                written(member, order, mix(seed, position), out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (position, item) in items.iter().enumerate() {
                if position > 0 {
                    out.push(',');
                }
                written(item, order, mix(seed, position), out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

/// The seed of the `position`th child of an object or array seeded `seed`.
fn mix(seed: u64, position: usize) -> u64 {
    seed.wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(u64::try_from(position).unwrap_or(u64::MAX))
        .wrapping_add(1)
}

/// `_type` last, the other members in the order they came.
fn type_last(entries: &mut Vec<(&String, &Value)>, _seed: u64) {
    entries.sort_by_key(|(name, _)| name.as_str() == "_type");
}

/// The members shuffled by `seed`, `_type` among them.
fn shuffled(entries: &mut Vec<(&String, &Value)>, seed: u64) {
    let mut state = seed | 1;
    for i in (1..entries.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let bound = u64::try_from(i).unwrap_or(u64::MAX).saturating_add(1);
        entries.swap(i, usize::try_from(state % bound).unwrap_or(0));
    }
}

/// The members in the order PostgreSQL `jsonb` keeps them: shorter names
/// first, then by their bytes.
fn jsonb(entries: &mut Vec<(&String, &Value)>, _seed: u64) {
    entries.sort_by(|(a, _), (b, _)| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
}

/// The allocations decoding `json` as a composition makes.
fn decoding(json: &str) -> u64 {
    allocation_counter::measure(|| {
        let read: Option<Composition> = from_canonical_json(json).ok();
        drop(read);
    })
    .count_total
}

#[test]
fn a_composition_with_type_late_decodes_without_a_json_tree() {
    let tree = serde_json::from_str::<Value>(IPS).unwrap();
    let (mut last, mut sorted) = (String::new(), String::new());
    written(&tree, type_last, 0, &mut last);
    written(&tree, jsonb, 0, &mut sorted);
    assert!(
        last.ends_with("\"_type\":\"COMPOSITION\"}"),
        "the root's _type is last"
    );
    let (canonical, type_last, jsonb) = (decoding(IPS), decoding(&last), decoding(&sorted));
    eprintln!(
        "the IPS composition decodes in {canonical} allocations in canonical order, \
         {jsonb} in jsonb's order and {type_last} with _type last"
    );
    assert!(
        jsonb <= canonical + JSONB_OVER_CANONICAL,
        "jsonb's order cost {jsonb} allocations against {canonical} in canonical order"
    );
    assert!(
        type_last <= TYPE_LAST,
        "_type last cost {type_last} allocations against {canonical} in canonical order"
    );
    let expected: Composition = from_canonical_json(IPS).unwrap();
    assert_eq!(expected, from_canonical_json::<Composition>(&last).unwrap());
    assert_eq!(
        expected,
        from_canonical_json::<Composition>(&sorted).unwrap()
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn a_composition_reads_alike_in_any_member_order(seed in any::<u64>()) {
        let mut reordered = String::new();
        written(&serde_json::from_str::<Value>(IPS).unwrap(), shuffled, seed, &mut reordered);
        let expected: Composition = from_canonical_json(IPS).unwrap();
        prop_assert_eq!(expected, from_canonical_json::<Composition>(&reordered).unwrap());
    }
}
