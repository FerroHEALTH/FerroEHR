// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test assertions/diagnostics/fixtures"
)]
//! The limit on what one operational template or flat form copies.
//!
//! No specification sets one: our own design. Each case compares the least limits that
//! small archetypes are built with.

use std::fmt::Write;

use openehr_adl::artefact::ArchetypeRepository;
use openehr_adl::flatten::{FlattenError, flat_form};
use openehr_adl::opt::{OptError, create_opt};
use openehr_am::v2_4::aom2::archetype::archetype::Archetype;

use super::nesting_bounds::{archetype_source, cluster_hrid, parse};

/// The archetype `concept`, a specialisation of `parent`, with `definition`.
fn archetype(concept: &str, parent: Option<&str>, definition: &str) -> Archetype {
    let parent = parent.map(cluster_hrid);
    parse(&archetype_source(
        &cluster_hrid(concept),
        parent.as_deref(),
        definition,
    ))
}

/// The least limit in bytes with which the last of `sources` has an operational template;
/// one byte less is refused as too many copies.
fn least(sources: &[Archetype]) -> usize {
    let root = sources.last().expect("a root");
    let mut repo = ArchetypeRepository::default();
    for source in sources {
        repo.insert(source.clone());
    }
    let (mut refused, mut taken) = (0, 1 << 20);
    while taken - refused > 1 {
        let limit = usize::midpoint(refused, taken);
        match create_opt(root, &repo.clone().with_max_copied_bytes(limit)) {
            Ok(_) => taken = limit,
            Err(OptError::TooManyCopies(over)) if over.limit == limit => refused = limit,
            Err(other) => panic!("{limit} bytes: {other:?}"),
        }
    }
    assert!(taken < 1 << 20, "the fixture is small");
    taken
}

/// The root `concept` with `nodes` under `items`.
fn items(concept: &str, nodes: &str) -> Archetype {
    let definition = format!("CLUSTER[id1] matches {{ items matches {{ {nodes} }} }}");
    archetype(concept, None, &definition)
}

/// A copy counts with all that is in it, and so does what is copied into it.
#[test]
fn references_count_what_they_copy() {
    let first = "CLUSTER[id2] matches { items matches { ELEMENT[id3] } }";
    let second = "CLUSTER[id4] matches { items matches {
        use_node CLUSTER[id5] /items[id2]
        use_node CLUSTER[id6] /items[id2]
    } }";
    let third = "CLUSTER[id7] matches { items matches {
        use_node CLUSTER[id8] /items[id4]
        use_node CLUSTER[id9] /items[id4]
    } }";
    let two = least(&[items("two", &format!("{first} {second}"))]);
    let three = least(&[items("three", &format!("{first} {second} {third}"))]);
    // The third holds the second twice, each with its own two copies of the first.
    assert!(three > 3 * two, "{three} is more than three times {two}");
}

/// A leaf counts with the values it lists, and a node with the tuples and the attributes
/// it holds.
#[test]
fn a_copy_counts_by_all_it_holds() {
    let copied = |node: &str| {
        let twice = format!("{node} use_node ELEMENT[id9] /items[id2]");
        least(&[items("holder", &twice)])
    };
    let plain = copied("ELEMENT[id2]");
    let values: Vec<String> = (0..200).map(|value| format!("\"value {value}\"")).collect();
    let listed = copied(&format!(
        "ELEMENT[id2] matches {{ value matches {{ DV_TEXT[id3] matches {{
            value matches {{ {} }} }} }} }}",
        values.join(", ")
    ));
    assert!(
        listed > plain + 200 * "value 1".len(),
        "{listed} and {plain}"
    );
    let rows: Vec<String> = (0..50)
        .map(|row| format!("[{{\"unit{row}\"}}, {{|0.0..{row}.5|}}]"))
        .collect();
    let tupled = copied(&format!(
        "ELEMENT[id2] matches {{ value matches {{ DV_QUANTITY[id3] matches {{
            [units, magnitude] matches {{ {} }} }} }} }}",
        rows.join(", ")
    ));
    assert!(tupled > plain + 50 * "unit1".len(), "{tupled} and {plain}");
}

/// An archetype counts whole each time it fills a node.
#[test]
fn fillers_count_each_time_they_are_used() {
    let using = |concept: &str, ids: &[&str]| {
        let hrid = cluster_hrid(concept);
        let uses: Vec<String> = ids
            .iter()
            .map(|id| format!("use_archetype CLUSTER[{id}, {hrid}]"))
            .collect();
        uses.join(" ")
    };
    let part = items("part", "ELEMENT[id2]");
    let copied = |ids: &[&str]| least(&[part.clone(), items("whole", &using("part", ids))]);
    let (one, two, three) = (
        copied(&["id2"]),
        copied(&["id2", "id3"]),
        copied(&["id2", "id3", "id4"]),
    );
    assert!(two > one, "{two} is more than {one}");
    // Each use after the first adds the definition, and the terminology counts once.
    assert_eq!(three - two, two - one);

    let half = items("half", &using("part", &["id2", "id3"]));
    let nested = least(&[
        part.clone(),
        half,
        items("whole", &using("half", &["id2", "id3"])),
    ]);
    assert!(nested > 2 * two - one, "{nested}, {two} and {one}");
}

/// A node that stays beside its two redefinitions is there three times.
#[test]
fn redefinitions_beside_the_node_count() {
    let parent = archetype(
        "parent",
        None,
        "CLUSTER[id1] matches { items matches {
            CLUSTER[id2] occurrences matches {0..*} matches { items matches { ELEMENT[id3] } }
        } }",
    );
    let copied = |redefinitions: &str| {
        let definition =
            format!("CLUSTER[id1.1] matches {{ items matches {{ {redefinitions} }} }}");
        least(&[
            parent.clone(),
            archetype("child", Some("parent"), &definition),
        ])
    };
    let first = "CLUSTER[id2.1] occurrences matches {0..1}";
    let second = "CLUSTER[id2.2] occurrences matches {0..1}";
    let one = copied(first);
    let two = copied(&format!("{first} {second}"));
    // One copy beside one redefinition, two beside two, and some bytes for the paths.
    assert!(2 * two > 3 * one, "{two} and {one}");
}

/// A reference that is redefined through its path is copied in the flat form.
#[test]
fn a_reference_redefined_through_its_path_counts() {
    let parent = archetype(
        "reference_parent",
        None,
        "CLUSTER[id1] matches { items matches {
            CLUSTER[id2] matches { items matches { ELEMENT[id3] occurrences matches {0..1} } }
            use_node CLUSTER[id4] /items[id2]
        } }",
    );
    let child = archetype(
        "reference_child",
        Some("reference_parent"),
        "CLUSTER[id1.1] matches {
            /items[id4]/items matches { ELEMENT[id3.1] occurrences matches {0..1} }
        }",
    );
    let mut repo = ArchetypeRepository::default();
    repo.insert(parent);
    let flat = flat_form(&child, &repo);
    assert!(flat.is_ok(), "{flat:?}");
    let refused = flat_form(&child, &repo.with_max_copied_bytes(1));
    assert!(
        matches!(refused, Err(FlattenError::TooManyCopies(over)) if over.limit == 1),
        "{refused:?}"
    );
}

/// An attribute that the operational template removes is kept as its path, which counts.
#[test]
fn a_removed_attribute_counts_by_its_path() {
    let deep = |attribute: &str| {
        let levels = 20;
        let mut open = String::new();
        for id in 2..levels + 2 {
            write!(open, "CLUSTER[id{id}] matches {{ items matches {{ ").expect("a String write");
        }
        let close = "} } ".repeat(levels);
        items(
            "removed",
            &format!("{open} CLUSTER[id90] matches {{ {attribute} }} {close}"),
        )
    };
    let kept = least(&[deep("items matches { ELEMENT[id91] }")]);
    let removed = least(&[deep(
        "items matches { ELEMENT[id91] } provider existence matches {0}",
    )]);
    // The path has 21 steps of `/items[idN]`, and the name of the attribute.
    assert!(
        removed - kept > 21 * "/items[id2]".len(),
        "{removed} with the removed attribute, {kept} without"
    );
}

/// The most memory this process held so far, in KiB; `None` where the system has no
/// `/proc/self/status`.
fn peak_kib() -> Option<usize> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// A compile that ends at a limit of 4 MiB holds less than 64 MiB more, so one that ends
/// at 32 MiB stays under 512 MiB, half of what the Helm chart gives the container.
#[test]
fn a_refused_compile_holds_a_bounded_amount() {
    let limit = 4 * 1024 * 1024;
    let mut nodes = String::from("CLUSTER[id2] matches { items matches { ELEMENT[id3] } } ");
    for level in 1..16 {
        let id = level * 10;
        let of = if level == 1 { 2 } else { id - 10 };
        write!(
            nodes,
            "CLUSTER[id{id}] matches {{ items matches {{
                use_node CLUSTER[id{}] /items[id{of}]
                use_node CLUSTER[id{}] /items[id{of}]
            }} }} ",
            id + 1,
            id + 2
        )
        .expect("a String write");
    }
    let root = items("held", &nodes);
    let repo = ArchetypeRepository::default().with_max_copied_bytes(limit);
    let before = peak_kib();
    let refused = create_opt(&root, &repo);
    assert!(
        matches!(refused, Err(OptError::TooManyCopies(over)) if over.limit == limit),
        "the references double sixteen times"
    );
    if let (Some(before), Some(after)) = (before, peak_kib()) {
        assert!(after - before < 64 * 1024, "{} KiB more", after - before);
    }
}
